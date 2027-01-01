use super::*;
use crate::output::shell_quote;
use crate::system::System;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const MAX_FILE: usize = 1024 * 1024;
const MAX_LINE: usize = 8 * 1024;
const MAX_NAME: usize = 64;
const KINDS: [&str; 7] = [
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
    "ssh-rsa",
];

pub struct Access {
    pub key: String,
    pub from: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Written {
    line: String,
    #[serde(default)]
    ended_the_file: bool,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    lines: Vec<Written>,
}

fn record_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "remote-direct")
}

fn record(ctx: &Ctx) -> Result<Record> {
    let path = record_path(ctx);
    match ctx.sys.read(&path)? {
        None => Ok(Record::default()),
        Some(bytes) => {
            serde_json::from_slice(&bytes).with_context(|| format!("{} is damaged", path.display()))
        }
    }
}

fn save(ctx: &Ctx, record: &Record) -> Result<()> {
    if record.lines.is_empty() {
        return ctx.sys.remove(&record_path(ctx)).map(|_| ());
    }
    write_atomic(ctx, &record_path(ctx), &serde_json::to_vec_pretty(record)?)
}

fn folder(ctx: &Ctx) -> PathBuf {
    ctx.home.join(".ssh")
}

pub fn file(ctx: &Ctx) -> PathBuf {
    folder(ctx).join("authorized_keys")
}

fn shown_file(ctx: &Ctx) -> String {
    ui::tilde(&ctx.home, &file(ctx))
}

fn existing(ctx: &Ctx) -> Result<Vec<u8>> {
    let (folder, file) = (folder(ctx), file(ctx));
    for path in [&folder, &file] {
        if ctx.sys.is_symlink(path) {
            bail!(
                "{} is a symbolic link, and heimr changes only the file itself",
                ui::tilde(&ctx.home, path)
            );
        }
    }
    if ctx.sys.exists(&folder) && !ctx.sys.is_dir(&folder) {
        bail!("{} is not a folder", ui::tilde(&ctx.home, &folder));
    }
    let bytes = ctx.sys.read(&file)?.unwrap_or_default();
    if bytes.len() > MAX_FILE {
        bail!("{} is larger than heimr reads", shown_file(ctx));
    }
    Ok(bytes)
}

fn quoted(what: &str, word: &str) -> Result<String> {
    let odd = word
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\' | '\u{2028}' | '\u{2029}'));
    if odd {
        bail!("{what} {word:?} contains a character that is not possible in a line of authorized_keys");
    }
    Ok(shell_quote(word))
}

fn command(ctx: &Ctx, binary: &str) -> Result<String> {
    let place = |what: &str, path: &Path| {
        let path = agent::absolute(path);
        quoted(what, &path.to_string_lossy())
    };
    if !Path::new(binary).is_absolute() || !ctx.sys.exists(Path::new(binary)) {
        bail!("heimr cannot determine the full path it runs from: {binary:?}");
    }
    let mut words = vec![
        quoted("the path of heimr", binary)?,
        "--repo".to_string(),
        place("the path of the repository", &ctx.repo)?,
    ];
    if let Some(name) = ctx.name_for_a_job() {
        words.push("--machine".into());
        words.push(quoted("the name of this Mac", name)?);
    }
    words.push("--state".into());
    words.push(place("the path of the state file", &ctx.state_path)?);
    words.push("remote serve".into());
    Ok(words.join(" "))
}

fn checked_from(from: &str) -> Result<()> {
    let fits = from.split(',').all(|part| {
        let part = part.strip_prefix('!').unwrap_or(part);
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || ".:/*?-_%".contains(c))
    });
    if fits && from.split(',').any(|part| !part.starts_with('!')) {
        return from.split(',').try_for_each(checked_part);
    }
    Err(ui::wrong_use(format!(
        "--from {from:?} is not a list of addresses such as 192.0.2.7,198.51.100.0/24"
    )))
}

fn wrong_part(part: &str, why: &str) -> anyhow::Error {
    ui::wrong_use(format!("--from {part}: {why}"))
}

fn checked_part(part: &str) -> Result<()> {
    let part = part.strip_prefix('!').unwrap_or(part);
    if let Some((address, length)) = part.split_once('/') {
        return checked_range(part, address, length);
    }
    let named = "sshd on macOS compares addresses and looks up no names, so this would never fit; give a full address, a range such as 198.51.100.0/24 or a pattern such as 192.0.2.*";
    if !part.contains(['*', '?']) {
        return address_in(part, part, named).map(|_| ());
    }
    let plain = part.split_once('%').map_or(part, |(plain, _)| plain);
    let numeric = |c: char| c.is_ascii_hexdigit() || ".:*?".contains(c);
    if plain.chars().all(numeric) {
        return Ok(());
    }
    Err(wrong_part(part, named))
}

fn address_in(part: &str, address: &str, otherwise: &str) -> Result<(IpAddr, String)> {
    let (plain, zone) = match address.split_once('%') {
        Some((plain, zone)) => (plain, format!("%{zone}")),
        None => (address, String::new()),
    };
    let ip = plain
        .parse::<IpAddr>()
        .ok()
        .filter(|ip| zone.is_empty() || ip.is_ipv6())
        .ok_or_else(|| wrong_part(part, otherwise))?;
    if let IpAddr::V6(long) = ip {
        if let Some(short) = long.to_ipv4_mapped() {
            let why = format!("sshd knows this address only as {short}");
            return Err(wrong_part(part, &why));
        }
    }
    Ok((ip, zone))
}

fn checked_range(part: &str, address: &str, length: &str) -> Result<()> {
    let refused = |why: String| Err(wrong_part(part, &why));
    let incomplete = "only a full address such as 198.51.100.0 can stand before the /";
    let (ip, zone) = address_in(part, address, incomplete)?;
    let (bits, value) = match ip {
        IpAddr::V4(ip) => (32, u128::from(u32::from(ip))),
        IpAddr::V6(ip) => (128, u128::from(ip)),
    };
    let digits = length.bytes().all(|b| b.is_ascii_digit());
    let Some(length) = length.parse::<u32>().ok().filter(|l| digits && *l <= bits) else {
        return refused(format!("a range of such addresses ends in /0 to /{bits}"));
    };
    let inside = u128::MAX.checked_shr(128 - bits + length).unwrap_or(0);
    let first = value & !inside;
    if first == value {
        return Ok(());
    }
    let first = match ip {
        IpAddr::V4(_) => IpAddr::from(Ipv4Addr::from(first as u32)),
        IpAddr::V6(_) => IpAddr::from(Ipv6Addr::from(first)),
    };
    refused(format!(
        "sshd takes a range only by its first address, which is {first}{zone}/{length}"
    ))
}

fn plain_name(comment: &str) -> String {
    comment
        .chars()
        .take(MAX_NAME)
        .map(|c| match c {
            '"' | '\\' => '-',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => '-',
        })
        .collect()
}

fn checked_key(ctx: &Ctx, given: &str) -> Result<Key> {
    let key = parse_key(&read_key(ctx, given)?)?;
    if !KINDS.contains(&key.kind.as_str()) || !is_whole(&key) {
        bail!(
            "{} is not a key heimr writes to authorized_keys",
            describe(&key)
        );
    }
    let comment = plain_name(&key.comment);
    Ok(Key { comment, ..key })
}

fn line_for(ctx: &Ctx, key: &Key, from: Option<&str>, binary: &str) -> Result<String> {
    let from = match from {
        Some(from) => {
            checked_from(from)?;
            format!("from=\"{from}\",")
        }
        None => String::new(),
    };
    let line = format!(
        "restrict,{from}command=\"{}\" {}",
        command(ctx, binary)?,
        key_line(key)
    );
    if line.len() > MAX_LINE {
        bail!("the line for authorized_keys would be longer than {MAX_LINE} characters");
    }
    Ok(line)
}

fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|b| *b == b'\n')
}

fn holds(bytes: &[u8], line: &str) -> bool {
    lines(bytes).any(|l| l == line.as_bytes())
}

fn blob_of(line: &str) -> Option<&str> {
    let start = line.rfind("\" ").map_or(0, |at| at + 2);
    line[start..].split_whitespace().nth(1)
}

fn names_key(line: &[u8], blob: &str) -> bool {
    let text = String::from_utf8_lossy(line);
    let text = text.trim_start();
    !text.starts_with('#') && text.split_whitespace().any(|word| word == blob)
}

pub struct Other {
    line: usize,
    shell: bool,
}

impl Other {
    pub fn text(&self, ctx: &Ctx) -> String {
        let place = format!("line {} of {}", self.line, shown_file(ctx));
        if self.shell {
            format!("{place} lets the key for direct requests start anything, a shell included, because it has no command")
        } else {
            format!("{place} lists the key for direct requests with rights heimr did not write")
        }
    }
}

fn starts_anything(line: &[u8], blob: &str) -> bool {
    let text = String::from_utf8_lossy(line).to_ascii_lowercase();
    let options = text.split(&blob.to_ascii_lowercase()).next();
    !options.is_some_and(|options| options.contains("command=\""))
}

fn others(bytes: &[u8], blob: &str, ours: &[Written]) -> Vec<Other> {
    let is_ours = |line: &[u8]| ours.iter().any(|w| w.line.as_bytes() == line);
    lines(bytes)
        .enumerate()
        .filter(|(_, line)| names_key(line, blob) && !is_ours(line))
        .map(|(at, line)| Other {
            line: at + 1,
            shell: starts_anything(line, blob),
        })
        .collect()
}

fn without_all(bytes: &mut Vec<u8>, written: &Written) -> usize {
    let mut removed = 0;
    while let Some(rest) = without(bytes, written) {
        *bytes = rest;
        removed += 1;
    }
    removed
}

fn without(bytes: &[u8], written: &Written) -> Option<Vec<u8>> {
    let line = written.line.as_bytes();
    let mut at = 0;
    for found in lines(bytes) {
        let end = at + found.len();
        if found != line {
            at = end + 1;
            continue;
        }
        let rest = bytes.get(end + 1..).unwrap_or_default();
        let joined = written.ended_the_file && rest.is_empty() && at > 0;
        let mut out = bytes[..at - usize::from(joined)].to_vec();
        out.extend_from_slice(rest);
        return Some(out);
    }
    None
}

fn with(bytes: &[u8], line: &str) -> (Vec<u8>, Written) {
    let ended_the_file = bytes.last().is_some_and(|b| *b != b'\n');
    let mut out = bytes.to_vec();
    if ended_the_file {
        out.push(b'\n');
    }
    out.extend_from_slice(line.as_bytes());
    out.push(b'\n');
    let written = Written {
        line: line.to_string(),
        ended_the_file,
    };
    (out, written)
}

fn not_opened(why: String, commands: Vec<String>) -> i32 {
    ui::failure(&ui::Failure {
        what: "Direct requests not allowed".into(),
        why: vec![why],
        commands,
    });
    2
}

fn off_here(ctx: &Ctx) -> Result<Option<&'static str>> {
    Ok(match load_grant(ctx)? {
        None => Some("remote control is off on this Mac, and a direct request needs it"),
        Some(grant) if grant.has_run_out() => {
            Some("the permission for remote control on this Mac has run out")
        }
        Some(_) => None,
    })
}

pub fn open(ctx: &Ctx, access: &Access, binary: &str) -> Result<i32> {
    if let Some(why) = off_here(ctx)? {
        return Ok(not_opened(why.into(), vec!["heimr remote setup".into()]));
    }
    let key = checked_key(ctx, &access.key)?;
    let line = line_for(ctx, &key, access.from.as_deref(), binary)?;
    if already_there(ctx, &key, &line)? {
        tell_what_is_missing(ctx);
        ui::done(
            Mark::Ok,
            "Direct requests with this key were already allowed.",
        );
        return Ok(0);
    }
    planned(ctx, &key, &line)?;
    ui::facts(&[
        ("key".into(), describe(&key)),
        ("may".into(), "start heimr remote serve over SSH and nothing else: no shell, no terminal, no forwarding".into()),
        (
            "from".into(),
            access.from.clone().unwrap_or_else(|| "any address".into()),
        ),
        ("kept".into(), format!("as a line in {}", shown_file(ctx))),
    ]);
    if !ctx.sys.person(ctx.interactive) {
        return Ok(not_opened(
            "a user at this Mac allows it, so heimr remote direct on asks in a terminal and has no --yes".into(),
            Vec::new(),
        ));
    }
    let question = "Let this key hand signed requests to heimr over SSH? y yes, n no";
    let answer = ctx.sys.ask(question, "no")?.unwrap_or_default();
    if !ui::is_yes(&answer) {
        ui::done(Mark::Skip, "Nothing changed.");
        return Ok(2);
    }
    put(ctx, &planned(ctx, &key, &line)?)?;
    log(
        ctx,
        &format!("allowed direct requests over SSH for {}", describe(&key)),
    );
    tell_what_is_missing(ctx);
    ui::done(Mark::Ok, "Direct requests with this key are allowed.");
    Ok(0)
}

fn already_there(ctx: &Ctx, key: &Key, line: &str) -> Result<bool> {
    let listed = record(ctx)?.lines;
    let known = listed.iter().any(|w| w.line == line);
    let bytes = existing(ctx)?;
    Ok(known && holds(&bytes, line) && others(&bytes, &key.blob, &listed).is_empty())
}

struct Change {
    meanwhile: Record,
    after: Record,
    bytes: Vec<u8>,
}

fn planned(ctx: &Ctx, key: &Key, line: &str) -> Result<Change> {
    let mut bytes = existing(ctx)?;
    let Record { lines: listed } = record(ctx)?;
    if let Some(other) = others(&bytes, &key.blob, &listed).first() {
        bail!(
            "line {} of {} already lists this key with rights of its own, and SSH may go by that line; delete it, or use another key",
            other.line,
            shown_file(ctx)
        );
    }
    let of_this_key = |w: &Written| blob_of(&w.line) == Some(key.blob.as_str());
    let (replaced, mut kept): (Vec<Written>, Vec<Written>) =
        listed.iter().cloned().partition(of_this_key);
    for written in &replaced {
        without_all(&mut bytes, written);
    }
    let (bytes, written) = with(&bytes, line);
    kept.push(written.clone());
    Ok(Change {
        meanwhile: Record {
            lines: listed.into_iter().chain([written]).collect(),
        },
        after: Record { lines: kept },
        bytes,
    })
}

fn put(ctx: &Ctx, change: &Change) -> Result<()> {
    let folder = folder(ctx);
    if !ctx.sys.exists(&folder) {
        let shown = folder.to_string_lossy().into_owned();
        let made = ctx.sys.run("/bin/mkdir", &["-m", "700", &shown])?;
        need(&made, "mkdir")?;
    }
    let file = file(ctx);
    let mode = (!ctx.sys.exists(&file)).then_some(0o600);
    save(ctx, &change.meanwhile)?;
    ctx.sys.write(&file, &change.bytes, mode)?;
    save(ctx, &change.after)
}

fn under_name(ctx: &Ctx, line: &str, (old, new): (&str, &str)) -> Result<Option<String>> {
    let repo = agent::absolute(&ctx.repo);
    let repo = quoted("the path of the repository", &repo.to_string_lossy())?;
    let place = format!(" --repo {repo}");
    let Some((front, rest)) = line.split_once(&place) else {
        return Ok(None);
    };
    let named = format!(" --machine {}", shell_quote(old));
    let rest = match rest.strip_prefix(&named) {
        Some(rest) if rest.starts_with(" --state ") => rest,
        None if rest.starts_with(" --state ") && agent::finds_itself(ctx, old) => rest,
        _ => return Ok(None),
    };
    let machine = match agent::finds_itself(ctx, new) {
        true => String::new(),
        false => format!(" --machine {}", quoted("the name of this Mac", new)?),
    };
    let line = format!("{front}{place}{machine}{rest}");
    if line.len() > MAX_LINE {
        bail!("the line for authorized_keys would be longer than {MAX_LINE} characters");
    }
    Ok(Some(line))
}

pub struct Renamed {
    change: Change,
    pub lines: usize,
}

pub fn renamed(ctx: &Ctx, names: (&str, &str)) -> Result<Renamed> {
    let mut record = record(ctx)?;
    let mut meanwhile = Record {
        lines: record.lines.clone(),
    };
    let mut lines = 0;
    let mut bytes = if record.lines.is_empty() {
        Vec::new()
    } else {
        existing(ctx)?
    };
    for written in &mut record.lines {
        let Some(line) = under_name(ctx, &written.line, names)? else {
            continue;
        };
        bytes = with_line(&bytes, &written.line, &line);
        written.line = line;
        meanwhile.lines.push(written.clone());
        lines += 1;
    }
    let change = Change {
        meanwhile,
        after: record,
        bytes,
    };
    Ok(Renamed { change, lines })
}

fn with_line(bytes: &[u8], old: &str, new: &str) -> Vec<u8> {
    let changed: Vec<&[u8]> = lines(bytes)
        .map(|line| match line == old.as_bytes() {
            true => new.as_bytes(),
            false => line,
        })
        .collect();
    changed.join(&b'\n')
}

pub fn put_renamed(ctx: &Ctx, renamed: &Renamed) -> Result<()> {
    put(ctx, &renamed.change)
}

pub fn remote_login(ctx: &Ctx) -> Option<bool> {
    use crate::areas::headless::{parse_disabled, SSHD};
    let listed = crate::launchd::ask(ctx.sys, &["print-disabled", "system"])
        .ok()
        .filter(Output::ok)?;
    parse_disabled(&listed.stdout_str()).get(SSHD).copied()
}

pub const LOGIN_OFF: &str =
    "Remote Login is off on this Mac, so no direct request arrives; switch it on in System Settings under General, Sharing";

fn tell_what_is_missing(ctx: &Ctx) {
    if remote_login(ctx) == Some(false) {
        ui::warn(LOGIN_OFF);
    }
    for path in [folder(ctx), file(ctx)] {
        let open = ctx.sys.mode_of(&path).is_some_and(|m| m & 0o022 != 0);
        if open {
            ui::warn(&format!(
                "other accounts may write to {}, and SSH ignores the keys there until `chmod go-w {}` ends that",
                ui::tilde(&ctx.home, &path),
                shell_quote(&path.to_string_lossy())
            ));
        }
    }
    if let Some(why) = agent::unanswered(ctx) {
        ui::warn(&why);
    }
}

struct Closed {
    removed: usize,
    left: Vec<Other>,
}

fn take_away(ctx: &Ctx) -> Result<Closed> {
    let mut record = record(ctx)?;
    let mut closed = Closed {
        removed: 0,
        left: Vec::new(),
    };
    if record.lines.is_empty() {
        return Ok(closed);
    }
    let before = existing(ctx)?;
    let mut bytes = before.clone();
    for written in record.lines.iter().rev() {
        closed.removed += without_all(&mut bytes, written);
    }
    record.lines.retain(|w| {
        let blob = blob_of(&w.line).unwrap_or_default();
        let left = others(&bytes, blob, &[]);
        let stays = !left.is_empty();
        closed.left.extend(left);
        stays
    });
    closed.left.sort_by_key(|other| other.line);
    closed.left.dedup_by_key(|other| other.line);
    if bytes != before {
        ctx.sys.write(&file(ctx), &bytes, None)?;
    }
    save(ctx, &record)?;
    Ok(closed)
}

fn tell_left(ctx: &Ctx, left: &[Other]) {
    for other in left {
        ui::warn(&format!("{}; delete it by hand", other.text(ctx)));
    }
}

pub fn close(ctx: &Ctx) -> Result<i32> {
    let closed = take_away(ctx)?;
    direct::clear(ctx);
    if closed.removed > 0 {
        log(ctx, "direct requests over SSH are no longer allowed");
    }
    tell_left(ctx, &closed.left);
    if !closed.left.is_empty() {
        ui::done(Mark::Warn, "Direct requests are not fully switched off.");
        return Ok(1);
    }
    ui::done(
        Mark::Ok,
        if closed.removed > 0 {
            "Direct requests are off."
        } else {
            "Direct requests were already off."
        },
    );
    Ok(0)
}

pub fn close_along(ctx: &Ctx) {
    direct::clear(ctx);
    match take_away(ctx) {
        Ok(closed) => {
            if closed.removed > 0 {
                ui::note(&format!(
                    "{} for direct requests {} removed from {}",
                    n(closed.removed, "line", "lines"),
                    if closed.removed == 1 { "is" } else { "are" },
                    shown_file(ctx)
                ));
            }
            tell_left(ctx, &closed.left);
        }
        Err(e) => ui::warn(&format!(
            "the line for direct requests remains in {}: {e:#}",
            shown_file(ctx)
        )),
    }
}

pub struct Known {
    pub key: String,
    pub from: Option<String>,
    pub there: bool,
    pub program: String,
    pub others: Vec<Other>,
}

fn between<'a>(text: &'a str, before: &str, after: &str) -> Option<&'a str> {
    let rest = text.split_once(before)?.1;
    rest.split_once(after).map(|(found, _)| found)
}

fn plain_word(word: &str) -> String {
    word.trim_matches('\'').replace("'\\''", "'")
}

pub fn setups_in(sys: &dyn System, folder: &Path) -> Vec<(PathBuf, PathBuf)> {
    let files = if sys.is_dir(folder) {
        sys.list_dir(folder).unwrap_or_default()
    } else {
        Vec::new()
    };
    let named = |path: &&PathBuf| {
        path.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with("remote-direct"))
    };
    let mut found = Vec::new();
    for path in files.iter().filter(named) {
        let bytes = sys.read(path).ok().flatten().unwrap_or_default();
        let record: Record = serde_json::from_slice(&bytes).unwrap_or_default();
        found.extend(record.lines.iter().filter_map(|w| {
            let (repo, state) =
                between(&w.line, " --repo ", " remote serve\"")?.split_once(" --state ")?;
            let repo = repo
                .split_once(" --machine ")
                .map_or(repo, |(repo, _)| repo);
            let places = (
                PathBuf::from(plain_word(repo)),
                PathBuf::from(plain_word(state)),
            );
            Some(places)
        }));
    }
    found.dedup();
    found
}

pub fn known(ctx: &Ctx) -> Result<Vec<Known>> {
    let record = record(ctx)?;
    if record.lines.is_empty() {
        return Ok(Vec::new());
    }
    let bytes = existing(ctx)?;
    let shown = |line: &str| {
        let at = line.rfind("\" ").map_or(0, |at| at + 2);
        parse_key(&line[at..]).map_or_else(|_| "an unknown key".into(), |key| describe(&key))
    };
    let program =
        |line: &str| plain_word(between(line, "command=\"", " --repo ").unwrap_or_default());
    let known = record.lines.iter().map(|w| Known {
        key: shown(&w.line),
        from: between(&w.line, "restrict,from=\"", "\"").map(String::from),
        there: holds(&bytes, &w.line),
        program: program(&w.line),
        others: others(&bytes, blob_of(&w.line).unwrap_or_default(), &record.lines),
    });
    Ok(known.collect())
}

pub(super) fn rows(ctx: &Ctx) -> Vec<(String, String)> {
    let known = match known(ctx) {
        Ok(known) => known,
        Err(e) => return vec![("direct".into(), format!("{e:#}"))],
    };
    known
        .iter()
        .map(|k| {
            let from = k.from.as_ref().map(|f| format!(" from {f}"));
            let gone = match k.others.first() {
                Some(other) => format!(", but {}", other.text(ctx)),
                None if k.there => String::new(),
                None => format!(", but the line is missing from {}", shown_file(ctx)),
            };
            let text = format!(
                "requests over SSH{} with {}{gone}",
                from.unwrap_or_default(),
                k.key
            );
            ("direct".to_string(), text)
        })
        .collect()
}
