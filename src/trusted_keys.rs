use crate::agent::Checked;
use crate::ctx::Ctx;
use crate::remote::{self, Key};
use crate::ui::{self, Mark};
use crate::{agent, release};
use anyhow::Result;
use std::path::{Path, PathBuf};

pub struct Remove<'a> {
    pub keys: &'a [String],
    pub yes: bool,
}

struct Held {
    key: Key,
    line: usize,
    authority: bool,
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

fn key_in(line: &str) -> Option<Key> {
    let words: Vec<&str> = line.split_whitespace().collect();
    (1..words.len()).find_map(|at| remote::parse_key(&words[at..].join(" ")).ok())
}

pub(crate) fn release_keys(text: &str) -> Vec<Key> {
    held_in(text, true).into_iter().map(|h| h.key).collect()
}

fn held_in(text: &str, named_above: bool) -> Vec<Held> {
    let mut out = Vec::new();
    let mut note = String::new();
    for (at, line) in text.lines().enumerate() {
        if is_comment(line) {
            note = line.trim_start().trim_start_matches('#').trim().into();
            continue;
        }
        let above = std::mem::take(&mut note);
        let Some(mut key) = key_in(line) else {
            continue;
        };
        if key.comment.is_empty() && named_above {
            key.comment = above;
        }
        let options = line.split(&key.blob).next().unwrap_or_default();
        out.push(Held {
            line: at,
            authority: options.to_ascii_lowercase().contains("cert-authority"),
            key,
        });
    }
    out
}

fn without(text: &str, gone: &[usize], named_above: bool) -> String {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let names_it = |at: usize| named_above && gone.contains(&(at + 1)) && is_comment(lines[at]);
    let kept = (0..lines.len()).filter(|at| !gone.contains(at) && !names_it(*at));
    kept.map(|at| lines[at]).collect()
}

fn picked(ctx: &Ctx, held: &[Held], given: &[String], list: &str) -> Result<Vec<String>> {
    let mut blobs = Vec::new();
    for word in given {
        let named: Vec<&Held> = held
            .iter()
            .filter(|h| remote::fingerprint(&h.key) == *word || h.key.comment == *word)
            .collect();
        let mut found: Vec<String> = named.iter().map(|h| h.key.blob.clone()).collect();
        if found.is_empty() {
            let read = remote::read_key(ctx, word).and_then(|line| remote::parse_key(&line));
            let read = read.ok().map(|key| key.blob);
            found.extend(read.filter(|blob| held.iter().any(|h| h.key.blob == *blob)));
        }
        found.sort();
        found.dedup();
        match found.as_slice() {
            [one] => blobs.push(one.clone()),
            [] => {
                return Err(ui::not_found(format!(
                    "{} is no key this Mac trusts here; {list} shows them",
                    ui::sanitize(word)
                )))
            }
            _ => {
                return Err(ui::wrong_use(format!(
                    "{} stands for several keys; give the fingerprint, {list} shows it",
                    ui::sanitize(word)
                )))
            }
        }
    }
    Ok(blobs)
}

fn table(held: &[Held]) {
    let mut table = ui::Table::new(&["key", "name"]);
    for h in held {
        let name = match (h.key.comment.as_str(), h.authority) {
            ("", true) => "signs certificates".to_string(),
            (name, true) => format!("{name}, signs certificates"),
            (name, false) => name.to_string(),
        };
        table.row(vec![remote::fingerprint(&h.key), ui::sanitize(&name)]);
    }
    ui::table(&table);
    ui::blank();
}

fn read(ctx: &Ctx, path: &Path) -> Result<String> {
    let bytes = ctx.sys.read(path)?.unwrap_or_default();
    String::from_utf8(bytes)
        .map_err(|_| anyhow::anyhow!("{} is not a text file", ui::tilde(&ctx.home, path)))
}

fn rows(held: &[Held], blobs: &[String], left: &str) -> Vec<(String, String)> {
    let shown = |goes: bool| {
        let some = held.iter().filter(|h| blobs.contains(&h.key.blob) == goes);
        let mut names: Vec<(String, String)> = Vec::new();
        for h in some {
            match names.iter_mut().find(|(blob, _)| *blob == h.key.blob) {
                Some((_, name)) if name.starts_with("SHA256:") => *name = remote::describe(&h.key),
                Some(_) => {}
                None => names.push((h.key.blob.clone(), remote::describe(&h.key))),
            }
        }
        let names: Vec<String> = names.into_iter().map(|(_, name)| name).collect();
        ui::sanitize(&names.join(", "))
    };
    let stays = match shown(false) {
        none if none.is_empty() => left.to_string(),
        some => some,
    };
    vec![("removed".into(), shown(true)), ("remaining".into(), stays)]
}

fn write_kept(ctx: &Ctx, path: &Path, held: &[Held], blobs: &[String]) -> Result<bool> {
    let text = read(ctx, path)?;
    let named_above = path == release::signers_path(ctx);
    let now = held_in(&text, named_above);
    let gone: Vec<usize> = now
        .iter()
        .filter(|h| blobs.contains(&h.key.blob))
        .map(|h| h.line)
        .collect();
    let file = ctx.sys.resolve(path);
    let mode = ctx.sys.mode_of(&file);
    let kept = without(&text, &gone, named_above);
    ctx.sys.write(&file, kept.as_bytes(), mode)?;
    Ok(held.iter().all(|h| blobs.contains(&h.key.blob)))
}

const NO_RELEASE_KEY: &str = "heimr upgrade leaves heimr itself out until a key is trusted";
const LIST_RELEASE: &str = "heimr release trust --list";

pub fn list_release(ctx: &Ctx) -> Result<i32> {
    let held = held_in(&read(ctx, &release::signers_path(ctx))?, true);
    if held.is_empty() {
        ui::hint("heimr release trust <key>", "trusts one");
        ui::done(
            Mark::Skip,
            &format!("No key for releases is trusted here; {NO_RELEASE_KEY}."),
        );
        return Ok(0);
    }
    table(&held);
    ui::done(
        Mark::Ok,
        "heimr upgrade installs a new heimr only when one of these signed its release.",
    );
    Ok(0)
}

pub fn remove_release(ctx: &Ctx, remove: &Remove) -> Result<i32> {
    let path = release::signers_path(ctx);
    let held = held_in(&read(ctx, &path)?, true);
    let blobs = picked(ctx, &held, remove.keys, LIST_RELEASE)?;
    ui::facts(&rows(&held, &blobs, &format!("no key; {NO_RELEASE_KEY}")));
    ui::blank();
    let command = again("heimr release trust", remove.keys);
    if !remove.yes && !crate::machines::agreed(ctx, "Stop trusting it for releases?", &command)? {
        return Ok(2);
    }
    if write_kept(ctx, &path, &held, &blobs)? {
        ctx.sys.remove(&path)?;
        ui::done(
            Mark::Ok,
            &format!("No key for releases is trusted here any more; {NO_RELEASE_KEY}."),
        );
        return Ok(0);
    }
    ui::done(
        Mark::Ok,
        "heimr upgrade no longer takes releases signed by it.",
    );
    Ok(0)
}

fn again(command: &str, keys: &[String]) -> String {
    let one = |k: &String| format!(" --remove {}", crate::output::shell_quote(k));
    format!("{command}{}", keys.iter().map(one).collect::<String>())
}

const LIST_COMMITS: &str = "heimr agent signers";
const NO_COMMIT_KEY: &str = "the agent applies nothing, because no commit passes any more";

fn commit_file(ctx: &Ctx) -> Result<Option<PathBuf>> {
    let policy = agent::load_policy(ctx)?;
    Ok(policy.signers.map(|p| ctx.expand_home(&p)))
}

fn with_names(ctx: &Ctx, mut held: Vec<Held>) -> Vec<Held> {
    let known = remote::granted_keys(ctx);
    for h in held.iter_mut().filter(|h| h.key.comment.is_empty()) {
        if let Some(named) = known.iter().find(|k| k.blob == h.key.blob) {
            h.key.comment = named.comment.clone();
        }
    }
    held
}

fn no_signers(ctx: &Ctx) -> i32 {
    ui::hint(
        "heimr agent install --signers <file>",
        "takes only commits signed by the keys in it",
    );
    let (mark, text) = match agent::checked_without_signers(ctx) {
        None => (Mark::Skip, "This Mac takes commits without a signature, so it trusts no single keys."),
        Some(Checked::ByNobody) => (Mark::Warn, "This Mac needs signed commits and names no key for them, so the agent applies nothing and heimr sync takes nothing."),
        Some(Checked::ByTheFleetKey) => (Mark::Skip, "This Mac takes only commits signed by the key heimr fleet key chose here."),
        Some(Checked::ByGit) => (Mark::Skip, "This Mac takes only commits signed by a key in the file Git names as gpg.ssh.allowedSignersFile."),
    };
    ui::done(mark, text);
    i32::from(mark == Mark::Warn)
}

pub fn list_commits(ctx: &Ctx) -> Result<i32> {
    let Some(path) = commit_file(ctx)? else {
        return Ok(no_signers(ctx));
    };
    let held = with_names(ctx, held_in(&read(ctx, &path)?, false));
    let shown = ui::tilde(&ctx.home, &path);
    if held.is_empty() {
        ui::done(
            Mark::Warn,
            &format!("{shown} holds no key; {NO_COMMIT_KEY}."),
        );
        return Ok(1);
    }
    table(&held);
    ui::done(
        Mark::Ok,
        &format!("The agent applies only commits signed by one of these, kept in {shown}."),
    );
    Ok(0)
}

fn still_sends(ctx: &Ctx, held: &[Held], blobs: &[String]) {
    let keys = remote::granted_keys(ctx);
    let sends = |blob: &String| keys.iter().any(|k| k.blob == *blob);
    let names: Vec<String> = held
        .iter()
        .filter(|h| blobs.contains(&h.key.blob) && sends(&h.key.blob))
        .map(|h| remote::describe(&h.key))
        .collect();
    if names.is_empty() {
        return;
    }
    let ends = match remote::allow_without(ctx, blobs) {
        Some(command) => format!("`{command}` ends that and leaves the other keys"),
        None => "`heimr remote off` ends that".into(),
    };
    let names = names.join(", ");
    ui::note(&format!(
        "{names} may still send requests to this Mac; {ends}"
    ));
}

pub fn remove_commits(ctx: &Ctx, remove: &Remove) -> Result<i32> {
    let Some(path) = commit_file(ctx)? else {
        no_signers(ctx);
        return Ok(1);
    };
    let held = with_names(ctx, held_in(&read(ctx, &path)?, false));
    let blobs = picked(ctx, &held, remove.keys, LIST_COMMITS)?;
    let mut shown = rows(&held, &blobs, &format!("no key; {NO_COMMIT_KEY}"));
    shown.push(("file".into(), ui::tilde(&ctx.home, &path)));
    ui::facts(&shown);
    ui::blank();
    ui::note("if the newest commit is signed by it, the agent applies nothing until one signed by a key that remains arrives");
    still_sends(ctx, &held, &blobs);
    let command = again("heimr agent signers", remove.keys);
    if !remove.yes && !crate::machines::agreed(ctx, "Stop taking commits signed by it?", &command)?
    {
        return Ok(2);
    }
    if write_kept(ctx, &path, &held, &blobs)? {
        ui::done(
            Mark::Warn,
            &format!("No key is left for commits; {NO_COMMIT_KEY}."),
        );
        return Ok(0);
    }
    ui::done(Mark::Ok, "The agent no longer takes commits signed by it.");
    Ok(0)
}
