use crate::areas::packages;
use crate::ctx::Ctx;
use crate::remote::{self, Key};
use crate::system::Output;
use crate::ui::{self, Mark};
use anyhow::{bail, Result};
use std::path::{Path, PathBuf};

const PREFIX: &str = "heimr-release.";

pub enum Wanted<'a> {
    Tag { name: &'a str, since: &'a str },
    Branch { name: &'a str, since: &'a str },
    Default { since: &'a str },
}

pub fn signers_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_file_name("release-signers")
}

pub fn signers(ctx: &Ctx) -> Vec<Key> {
    let Ok(Some(bytes)) = ctx.sys.read(&signers_path(ctx)) else {
        return Vec::new();
    };
    let mut comment = String::new();
    let mut keys = Vec::new();
    for line in String::from_utf8_lossy(&bytes).lines() {
        if let Some(c) = line.strip_prefix("# ") {
            comment = c.to_string();
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [_, _, kind, blob] = words[..] {
            if let Ok(mut key) = remote::parse_key(&format!("{kind} {blob}")) {
                key.comment = std::mem::take(&mut comment);
                keys.push(key);
            }
        }
    }
    keys
}

fn signers_text(keys: &[Key]) -> String {
    keys.iter()
        .enumerate()
        .map(|(i, k)| {
            let note = if k.comment.is_empty() {
                String::new()
            } else {
                format!("# {}\n", k.comment)
            };
            format!(
                "{note}release{i} namespaces=\"git\" {} {}\n",
                k.kind, k.blob
            )
        })
        .collect()
}

pub fn trust(ctx: &Ctx, given: &[String]) -> Result<i32> {
    let mut keys: Vec<Key> = Vec::new();
    for g in given {
        let key = remote::parse_key(&remote::read_key(ctx, g)?)?;
        if !keys.iter().any(|k| k.blob == key.blob) {
            keys.push(key);
        }
    }
    if keys.is_empty() {
        bail!("name the public key that signs heimr's releases, a .pub file or the key line");
    }
    let path = signers_path(ctx);
    let tmp = path.with_extension("tmp");
    ctx.sys
        .write(&tmp, signers_text(&keys).as_bytes(), Some(0o600))?;
    ctx.sys.rename(&tmp, &path)?;
    let shown: Vec<String> = keys.iter().map(remote::describe).collect();
    ui::done(
        Mark::Ok,
        &format!(
            "heimr upgrade now installs a new heimr only when its release is signed by {}.",
            shown.join(" or ")
        ),
    );
    Ok(0)
}

fn owned(ctx: &Ctx, dir: &Path) -> bool {
    dir.parent() == Some(ctx.sys.temp_dir().as_path())
        && dir
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(PREFIX))
}

pub fn clean(ctx: &Ctx, dir: &Path) {
    if owned(ctx, dir) {
        let _ = ctx.sys.run("/bin/rm", &["-rf", &dir.to_string_lossy()]);
    }
}

fn scratch(ctx: &Ctx) -> Result<PathBuf> {
    let template = ctx.sys.temp_dir().join(format!("{PREFIX}XXXXXXXX"));
    let o = ctx
        .sys
        .run("/usr/bin/mktemp", &["-d", &template.to_string_lossy()])?;
    let dir = PathBuf::from(o.stdout_str().trim());
    if !o.ok() || !owned(ctx, &dir) {
        bail!(
            "could not create a folder to check the release in: {}",
            why(&o)
        );
    }
    Ok(dir)
}

fn why(o: &Output) -> String {
    match o.stderr.trim() {
        "" => format!("exit {}", o.code),
        text => text.to_string(),
    }
}

fn git(ctx: &Ctx, dir: &Path, args: &[&str]) -> Result<Output> {
    let d = format!("--git-dir={}", dir.display());
    let mut full = vec![d.as_str()];
    full.extend(args);
    ctx.sys.run("git", &full)
}

fn check(ctx: &Ctx, url: &str, wanted: &Wanted, dir: &Path, signers: &Path) -> Result<()> {
    let d = dir.to_string_lossy().into_owned();
    let o = ctx.sys.run("git", &["init", "--quiet", "--bare", &d])?;
    if !o.ok() {
        bail!(
            "could not create a repository to check the release in: {}",
            why(&o)
        );
    }
    let local = match wanted {
        Wanted::Tag { name, .. } => format!("refs/tags/{name}"),
        Wanted::Branch { name, .. } => format!("refs/heads/{name}"),
        Wanted::Default { .. } => "refs/heads/heimr".to_string(),
    };
    let release = Release {
        ctx,
        url,
        wanted,
        dir,
        local,
    };
    release.fetch()?;
    release.verify(signers)?;
    release.builds_on()?;
    if !matches!(wanted, Wanted::Tag { .. }) {
        let o = git(ctx, dir, &["symbolic-ref", "HEAD", &release.local])?;
        if !o.ok() {
            bail!("could not point HEAD at the checked release: {}", why(&o));
        }
    }
    release.lands_here()
}

struct Release<'a> {
    ctx: &'a Ctx<'a>,
    url: &'a str,
    wanted: &'a Wanted<'a>,
    dir: &'a Path,
    local: String,
}

impl Release<'_> {
    fn what(&self) -> String {
        match self.wanted {
            Wanted::Tag { name, .. } => format!("the tag {name}"),
            Wanted::Branch { name, .. } => format!("the newest commit on {name}"),
            Wanted::Default { .. } => "the newest commit on the default branch".to_string(),
        }
    }

    fn fetch(&self) -> Result<()> {
        let (local, url) = (&self.local, self.url);
        let spec = match self.wanted {
            Wanted::Default { .. } => format!("+HEAD:{local}"),
            _ => format!("+{local}:{local}"),
        };
        let env = packages::git_env();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let o = self.ctx.sys.run_env_timeout(
            "git",
            &[
                &format!("--git-dir={}", self.dir.to_string_lossy()),
                "fetch",
                "--quiet",
                "--no-tags",
                "--",
                url,
                &spec,
            ],
            &env,
            300,
        )?;
        if !o.ok() {
            bail!("fetching {local} from {url} failed: {}", why(&o));
        }
        Ok(())
    }

    fn verify(&self, signers: &Path) -> Result<()> {
        let allowed = format!("gpg.ssh.allowedSignersFile={}", signers.display());
        let verb = match self.wanted {
            Wanted::Tag { .. } => "verify-tag",
            _ => "verify-commit",
        };
        let o = git(
            self.ctx,
            self.dir,
            &[
                "-c",
                &allowed,
                "-c",
                "gpg.ssh.program=/usr/bin/ssh-keygen",
                "-c",
                "gpg.program=/usr/bin/false",
                "-c",
                "gpg.x509.program=/usr/bin/false",
                verb,
                &self.local,
            ],
        )?;
        if !o.ok() {
            bail!(
                "{} of {} is not signed by a key that `heimr release trust` named on this Mac",
                self.what(),
                self.url
            );
        }
        Ok(())
    }

    fn target(&self) -> Result<(String, &str)> {
        let local = &self.local;
        match self.wanted {
            Wanted::Tag { name, since } => {
                let o = git(self.ctx, self.dir, &["cat-file", "tag", local])?;
                let named = o
                    .stdout_str()
                    .lines()
                    .take_while(|l| !l.is_empty())
                    .find_map(|l| l.strip_prefix("tag ").map(str::to_string));
                if !o.ok() || named.as_deref() != Some(*name) {
                    bail!(
                        "the tag {name} of {} carries the signed tag {}, an older release under a new name",
                        self.url,
                        named.unwrap_or_default()
                    );
                }
                Ok((format!("{local}^{{commit}}"), *since))
            }
            Wanted::Branch { since, .. } | Wanted::Default { since } => Ok((local.clone(), *since)),
        }
    }

    fn builds_on(&self) -> Result<()> {
        let (target, since) = self.target()?;
        let o = git(
            self.ctx,
            self.dir,
            &["merge-base", "--is-ancestor", since, &target],
        )?;
        if !o.ok() {
            let short: String = since.chars().take(7).collect();
            bail!(
                "{} of {} does not build on the installed commit {short}, and heimr never moves to an older or unrelated commit by itself",
                self.what(),
                self.url
            );
        }
        Ok(())
    }

    fn lands_here(&self) -> Result<()> {
        let (url, dir) = (self.url, self.dir);
        let env = redirect(url, dir);
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let o = self
            .ctx
            .sys
            .run_env("git", &["ls-remote", "--get-url", "--", url], &env)?;
        let lands = o.stdout_str().trim().to_string();
        if !o.ok() || lands != format!("file://{}", dir.display()) {
            bail!("a url.insteadOf rule in the Git configuration sends {url} to {lands}, so cargo would not build the checked copy");
        }
        Ok(())
    }
}

pub fn fetch_verified(ctx: &Ctx, url: &str, wanted: &Wanted) -> Result<PathBuf> {
    if signers(ctx).is_empty() {
        bail!("no key is trusted to sign heimr's releases on this Mac; heimr release trust <key.pub> names the key that signs them");
    }
    let dir = scratch(ctx)?;
    match check(ctx, url, wanted, &dir, &signers_path(ctx)) {
        Ok(()) => Ok(dir),
        Err(e) => {
            clean(ctx, &dir);
            Err(e)
        }
    }
}

pub fn redirect(url: &str, dir: &Path) -> Vec<(String, String)> {
    vec![
        ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
        ("GIT_CONFIG_PARAMETERS".into(), String::new()),
        ("GIT_CONFIG_COUNT".into(), "1".into()),
        (
            "GIT_CONFIG_KEY_0".into(),
            format!("url.file://{}.insteadOf", dir.display()),
        ),
        ("GIT_CONFIG_VALUE_0".into(), url.to_string()),
    ]
}
