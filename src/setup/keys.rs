use super::offer::OFFER_NAMESPACE;
use super::{describe_line, person_here, print_of, row};
use crate::ctx::Ctx;
use crate::remote::{self, Signer};
use crate::ui::{self, Mark, PickItem};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const SECRETIVE_SOCKET: &str =
    "Library/Containers/com.maxgoedjen.Secretive.SecretAgent/Data/socket.ssh";
const SECRETIVE_APP: &str = "/Applications/Secretive.app";
const ONE_PASSWORD_SOCKET: &str = "Library/Group Containers/2BUA8C4S2C.com.1password/t/agent.sock";
const NEW_KEY_FILE: &str = "~/.ssh/heimr-fleet";
const KEY_CHECK: &[u8] = b"heimr checks that this key can sign\n";
const SESSION_AGENT: &str = "SSH agent";

#[derive(Debug, Clone, PartialEq)]
pub struct KeyChoice {
    pub label: String,
    pub source: String,
    pub signer: Signer,
    pub first: bool,
}

fn agent_sockets(ctx: &Ctx) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, rel) in [
        ("Secretive", SECRETIVE_SOCKET),
        ("1Password", ONE_PASSWORD_SOCKET),
    ] {
        let socket = ctx.home.join(rel);
        if ctx.sys.exists(&socket) {
            out.push((name.to_string(), socket.to_string_lossy().into_owned()));
        }
    }
    if let Some(socket) = ctx.sys.env_var("SSH_AUTH_SOCK") {
        let resolved = ctx.sys.resolve(Path::new(&socket));
        let listed = out
            .iter()
            .any(|(_, s)| ctx.sys.resolve(Path::new(s)) == resolved);
        if !listed {
            out.push((SESSION_AGENT.to_string(), socket));
        }
    }
    out
}

fn keys_in_agent(ctx: &Ctx, socket: &str) -> Vec<remote::Key> {
    let listed =
        ctx.sys
            .run_env_timeout("/usr/bin/ssh-add", &["-L"], &[("SSH_AUTH_SOCK", socket)], 5);
    match listed {
        Ok(o) if o.ok() => o
            .stdout_str()
            .lines()
            .filter_map(|l| remote::parse_key(l).ok())
            .collect(),
        _ => Vec::new(),
    }
}

fn agent_choices(ctx: &Ctx) -> Vec<KeyChoice> {
    let mut out = Vec::new();
    for (name, socket) in agent_sockets(ctx) {
        for key in keys_in_agent(ctx, &socket) {
            out.push(KeyChoice {
                label: key_name(&key),
                source: name.clone(),
                signer: Signer {
                    line: remote::key_line(&key),
                    file: None,
                    agent: (name != SESSION_AGENT).then(|| socket.clone()),
                },
                first: false,
            });
        }
    }
    out
}

fn key_name(key: &remote::Key) -> String {
    if key.comment.is_empty() {
        "key without a name".to_string()
    } else {
        key.comment.clone()
    }
}

fn file_choices(ctx: &Ctx) -> Vec<KeyChoice> {
    let dir = ctx.home.join(".ssh");
    let Ok(entries) = ctx.sys.list_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for path in entries {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let Some(stem) = name.strip_suffix(".pub") else {
            continue;
        };
        if !ctx.sys.exists(&dir.join(stem)) {
            continue;
        }
        let Ok(Some(bytes)) = ctx.sys.read(&path) else {
            continue;
        };
        let Ok(key) = remote::parse_key(String::from_utf8_lossy(&bytes).trim()) else {
            continue;
        };
        out.push(KeyChoice {
            label: stem.to_string(),
            source: "~/.ssh".to_string(),
            signer: Signer {
                line: remote::key_line(&key),
                file: Some(format!("~/.ssh/{stem}")),
                agent: None,
            },
            first: false,
        });
    }
    out
}

fn git_signs_with(ctx: &Ctx) -> Option<String> {
    let config = |name: &str| {
        remote::git(ctx, &["config", "--get", name])
            .ok()
            .filter(|o| o.ok())
            .map(|o| remote::trimmed(&o))
            .filter(|v| !v.is_empty())
    };
    if config("gpg.format")? != "ssh" {
        return None;
    }
    let key = config("user.signingkey")?;
    let given = key.strip_prefix("key::").unwrap_or(&key);
    [given.to_string(), format!("{given}.pub")]
        .iter()
        .find_map(|k| remote::read_key(ctx, k).ok())
        .map(|line| print_of(&line))
}

pub fn key_choices(ctx: &Ctx) -> Vec<KeyChoice> {
    let git = git_signs_with(ctx);
    let used = remote::load_fleet(ctx)
        .signer
        .map(|signer| print_of(&signer.line));
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<KeyChoice> = Vec::new();
    for choice in agent_choices(ctx).into_iter().chain(file_choices(ctx)) {
        let print = print_of(&choice.signer.line);
        if !seen.contains(&print) {
            seen.push(print);
            out.push(choice);
        }
    }
    let rank = |c: &KeyChoice| {
        let print = print_of(&c.signer.line);
        if used.as_deref() == Some(print.as_str()) {
            0
        } else if c.label.to_lowercase().contains("heimr") {
            1
        } else if git.as_deref() == Some(print.as_str()) {
            2
        } else {
            3
        }
    };
    out.sort_by_key(rank);
    for choice in &mut out {
        choice.first = rank(choice) < 3;
        if rank(choice) == 0 {
            choice.source.push_str(", in use");
        }
    }
    out
}

enum KeyRow {
    Key(usize),
    Secretive,
    File,
    Other,
}

fn key_rows(ctx: &Ctx, choices: &[KeyChoice]) -> Vec<(KeyRow, PickItem)> {
    let width = choices
        .iter()
        .map(|c| c.source.chars().count())
        .max()
        .unwrap_or(0);
    let listed = |first: bool| -> Vec<(KeyRow, PickItem)> {
        choices
            .iter()
            .enumerate()
            .filter(|(_, c)| c.first == first)
            .map(|(at, c)| {
                let detail = format!("{:<width$}  {}", c.source, print_of(&c.signer.line));
                (KeyRow::Key(at), row(c.label.clone(), detail))
            })
            .collect()
    };
    let mut rows = listed(true);
    if ctx.sys.exists(Path::new(SECRETIVE_APP)) || ctx.sys.exists(&ctx.home.join(SECRETIVE_SOCKET))
    {
        rows.push((
            KeyRow::Secretive,
            row("Create a key in Secretive", "opens the app"),
        ));
    }
    rows.push((KeyRow::File, row("Create a key file", NEW_KEY_FILE)));
    rows.push((
        KeyRow::Other,
        row("Another key", "paste a public key line or name a file"),
    ));
    rows.extend(listed(false));
    rows
}

fn choose_signer(ctx: &Ctx) -> Result<Option<Signer>> {
    let mut before: Option<Vec<String>> = None;
    loop {
        let choices = key_choices(ctx);
        if let Some(found) = new_since(&choices, before.take().as_deref()) {
            if signs(ctx, &found) {
                return Ok(Some(found));
            }
        }
        let rows = key_rows(ctx, &choices);
        let items: Vec<PickItem> = rows.iter().map(|(_, item)| item.clone()).collect();
        let question = "Which key signs requests from this Mac?";
        let Some(at) = ctx.sys.pick_one(question, &items)? else {
            return Ok(None);
        };
        match &rows[at].0 {
            KeyRow::Key(choice) => {
                let signer = choices[*choice].signer.clone();
                if signs(ctx, &signer) {
                    return Ok(Some(signer));
                }
            }
            KeyRow::Secretive => {
                before = Some(choices.iter().map(|c| print_of(&c.signer.line)).collect());
                open_secretive(ctx)?;
            }
            KeyRow::File => {
                if let Some(signer) = new_key_file(ctx)?.filter(|s| signs(ctx, s)) {
                    return Ok(Some(signer));
                }
            }
            KeyRow::Other => {
                if let Some(signer) = typed_key(ctx)? {
                    return Ok(Some(signer));
                }
            }
        }
    }
}

fn signs(ctx: &Ctx, signer: &Signer) -> bool {
    match remote::sign_as(ctx, signer, OFFER_NAMESPACE, KEY_CHECK) {
        Ok(_) => true,
        Err(e) => {
            ui::warn(&format!(
                "this Mac cannot sign with that key: {e:#}; choose another"
            ));
            false
        }
    }
}

fn new_since(choices: &[KeyChoice], before: Option<&[String]>) -> Option<Signer> {
    let before = before?;
    let mut new = choices
        .iter()
        .filter(|c| !before.contains(&print_of(&c.signer.line)));
    match (new.next(), new.next()) {
        (Some(only), None) => Some(only.signer.clone()),
        _ => None,
    }
}

fn open_secretive(ctx: &Ctx) -> Result<()> {
    let opened = ctx.sys.run("open", &["-a", "Secretive"])?;
    if !opened.ok() {
        ui::warn(&format!(
            "Secretive did not open: {}",
            remote::first_line(&opened.stderr)
        ));
    }
    ctx.sys.ask(
        "Create a key there, for example named heimr fleet, then press Return",
        "",
    )?;
    Ok(())
}

fn new_key_file(ctx: &Ctx) -> Result<Option<Signer>> {
    let path = ctx.expand_home(NEW_KEY_FILE);
    if !ctx.sys.exists(&path) {
        let comment = format!("heimr fleet {}", ctx.machine);
        let shown = path.to_string_lossy().into_owned();
        let folder = ctx.home.join(".ssh");
        let _ = ctx.sys.run(
            "/bin/mkdir",
            &["-p", "-m", "700", &folder.to_string_lossy()],
        );
        let code = ctx.sys.run_inherit(
            "/usr/bin/ssh-keygen",
            &["-q", "-t", "ed25519", "-C", &comment, "-f", &shown],
        )?;
        if code != 0 {
            ui::warn(&format!("ssh-keygen could not create {NEW_KEY_FILE}"));
            return Ok(None);
        }
    }
    Ok(Some(signer_from(ctx, NEW_KEY_FILE)?))
}

fn typed_key(ctx: &Ctx) -> Result<Option<Signer>> {
    let Some(text) = ctx.sys.ask("Public key line or key file", "")? else {
        return Ok(None);
    };
    if text.is_empty() {
        return Ok(None);
    }
    match checked_signer(ctx, &text) {
        Ok(signer) => Ok(Some(signer)),
        Err(e) => {
            ui::warn(&format!("{e:#}"));
            Ok(None)
        }
    }
}

fn checked_signer(ctx: &Ctx, given: &str) -> Result<Signer> {
    let signer = signer_from(ctx, given)?;
    remote::sign_as(ctx, &signer, OFFER_NAMESPACE, KEY_CHECK)
        .context("this Mac cannot sign with the given key")?;
    Ok(signer)
}

pub fn signer_from(ctx: &Ctx, given: &str) -> Result<Signer> {
    if ["ssh-", "ecdsa-", "sk-"]
        .iter()
        .any(|p| given.starts_with(p))
    {
        let line = remote::read_key(ctx, given)?;
        return Ok(with_agent(ctx, line));
    }
    let path = from_here(ctx, given);
    let bytes = ctx
        .sys
        .read(&path)?
        .with_context(|| format!("{given} does not exist"))?;
    if String::from_utf8_lossy(&bytes).contains("PRIVATE KEY") {
        return Ok(Signer {
            line: public_of(ctx, &path)?,
            file: Some(ui::tilde(&ctx.home, &path)),
            agent: None,
        });
    }
    let line = remote::read_key(ctx, given)?;
    let private = given
        .strip_suffix(".pub")
        .map(|p| from_here(ctx, p))
        .filter(|p| ctx.sys.exists(p));
    Ok(match private {
        Some(p) => Signer {
            line,
            file: Some(ui::tilde(&ctx.home, &p)),
            agent: None,
        },
        None => with_agent(ctx, line),
    })
}

fn from_here(ctx: &Ctx, given: &str) -> PathBuf {
    let path = ctx.expand_home(given);
    if path.is_absolute() {
        return path;
    }
    match std::env::current_dir() {
        Ok(dir) => dir.join(path),
        Err(_) => path,
    }
}

fn public_of(ctx: &Ctx, private: &Path) -> Result<String> {
    let public = PathBuf::from(format!("{}.pub", private.display()));
    if let Some(bytes) = ctx.sys.read(&public)? {
        let line = String::from_utf8_lossy(&bytes);
        return Ok(remote::key_line(&remote::parse_key(line.trim())?));
    }
    let derived = ctx.sys.run(
        "/usr/bin/ssh-keygen",
        &["-y", "-f", &private.to_string_lossy()],
    )?;
    if !derived.ok() {
        bail!(
            "ssh-keygen could not read {}: {}",
            private.display(),
            remote::first_line(&derived.stderr)
        );
    }
    Ok(remote::key_line(&remote::parse_key(
        derived.stdout_str().trim(),
    )?))
}

fn with_agent(ctx: &Ctx, line: String) -> Signer {
    let print = print_of(&line);
    let agent = agent_sockets(ctx)
        .into_iter()
        .find(|(_, socket)| {
            keys_in_agent(ctx, socket)
                .iter()
                .any(|k| remote::fingerprint(k) == print)
        })
        .filter(|(name, _)| name != SESSION_AGENT)
        .map(|(_, socket)| socket);
    Signer {
        line,
        file: None,
        agent,
    }
}

pub(super) fn signer_for(ctx: &Ctx, given: Option<&str>) -> Result<Option<Signer>> {
    let stored = remote::load_fleet(ctx).signer;
    let signer = match (given, &stored) {
        (Some(text), _) => Some(checked_signer(ctx, text)?),
        (None, Some(stored)) => Some(stored.clone()),
        (None, None) => choose_signer(ctx)?,
    };
    if let Some(same) = signer.as_ref().filter(|s| stored.as_ref() == Some(*s)) {
        ui::mark(Mark::Ok, &signed_with(&same.line));
    }
    Ok(signer)
}

pub(super) fn say_new_signer(ctx: &Ctx, before: Option<&Signer>, signer: &Signer) {
    if before == Some(signer) {
        return;
    }
    ui::mark(Mark::Ok, &signed_with(&signer.line));
    if let Some(old) = before {
        note_old_key(ctx, old, signer);
    }
}

fn note_old_key(ctx: &Ctx, old: &Signer, signer: &Signer) {
    if print_of(&old.line) == print_of(&signer.line) {
        return;
    }
    ui::note("Macs that allow the old key refuse requests from the new one until `heimr fleet add <machine>` offers it to them");
    if remote::commits_signed_with(ctx, signer) {
        return;
    }
    let earlier = remote::load_fleet(ctx).commit_signer;
    if [Some(old), earlier.as_ref()]
        .into_iter()
        .flatten()
        .any(|s| remote::commits_signed_with(ctx, s))
    {
        ui::note("Git still signs the commits in this repository with the old key; `heimr fleet add <machine> --mode manage` changes that too");
    }
}

fn signed_with(line: &str) -> String {
    format!(
        "Requests from this Mac are signed with {}",
        describe_line(line)
    )
}

pub fn key(ctx: &Ctx, given: Option<&str>) -> Result<i32> {
    let stored = remote::load_fleet(ctx).signer;
    let signer = match given {
        Some(text) => Some(checked_signer(ctx, text)?),
        None if person_here(ctx) => choose_signer(ctx)?,
        None => {
            return Ok(match stored {
                Some(s) => {
                    ui::done(Mark::Ok, &format!("{}.", signed_with(&s.line)));
                    0
                }
                None => {
                    ui::failure(&ui::Failure {
                        what: "No key chosen".into(),
                        why: vec![
                            "heimr lists this Mac's keys only in an interactive terminal; --key selects one without asking".into(),
                        ],
                        commands: vec!["heimr fleet key --key ~/.ssh/control.pub".into()],
                    });
                    2
                }
            });
        }
    };
    let Some(signer) = signer else {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    };
    remote::remember_signer(ctx, &signer)?;
    if let Some(old) = &stored {
        note_old_key(ctx, old, &signer);
    }
    ui::done(Mark::Ok, &format!("{}.", signed_with(&signer.line)));
    Ok(0)
}
