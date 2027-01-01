use crate::areas::{Area, AreaKind, Done, PutBack};
use crate::copies;
use crate::ctx::Ctx;
use crate::links::{self, Way};
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::only_copy;
use crate::plistutil::{self, Held};
use crate::secrets::{self, leftover, seen::Seen, Side};
use crate::tomlutil::{self, Layer};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use toml_edit::DocumentMut;

pub struct Files;

pub fn sha256(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

pub const UNSAFE_MODE: u32 = 0o7022;

pub fn parse_mode(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim_start_matches("0o"), 8)
        .ok()
        .filter(|m| *m <= 0o777 && m & UNSAFE_MODE == 0)
}

fn login_fields(rel: &str) -> Option<(&'static [&'static str], &'static str)> {
    Some(match rel {
        ".config/gh/hosts.yml" => (&["oauth_token"], "holds a GitHub token"),
        ".docker/config.json" => (&["\"auth\""], "holds registry logins"),
        ".npmrc" => (&["_authToken", "_password"], "holds an npm token"),
        ".pypirc" => (&["password"], "holds a PyPI password"),
        _ => return None,
    })
}

fn login_in(rel: &str, data: &[u8]) -> Option<(&'static str, bool)> {
    let has = |needle: &&str| data.windows(needle.len()).any(|w| w == needle.as_bytes());
    let rel = rel.to_lowercase();
    let (names, what) = login_fields(&rel).filter(|(names, _)| names.iter().any(has))?;
    Some((what, leftover::only_variables(&rel, data, names)))
}

pub fn login_in_a_variable(rel: &str, data: &[u8]) -> bool {
    login_in(rel, data).is_some_and(|(_, variable)| variable)
}

pub fn credentials(rel: &str, data: &[u8]) -> Option<&'static str> {
    match rel.to_lowercase().as_str() {
        ".netrc" | "_netrc" => Some("holds logins for servers (netrc)"),
        ".git-credentials" => Some("holds Git passwords in clear text"),
        ".pgpass" => Some("holds database passwords"),
        ".aws/credentials" => Some("holds AWS access keys"),
        _ => login_in(rel, data)
            .filter(|(_, variable)| !variable)
            .map(|(what, _)| what),
    }
}

const DATA_IN_DATA: usize = 4;

const KEY_MARKERS: &[&[u8]] = &[b"PRIVATE KEY-----", b"PuTTY-User-Key-File-"];

const TOKENS: &[(&str, usize, &str)] = &[
    ("ghp_", 36, "a GitHub"),
    ("gho_", 36, "a GitHub"),
    ("ghu_", 36, "a GitHub"),
    ("ghs_", 36, "a GitHub"),
    ("ghr_", 36, "a GitHub"),
    ("github_pat_", 50, "a GitHub"),
    ("glpat-", 20, "a GitLab"),
    ("xoxb-", 10, "a Slack"),
    ("xoxp-", 10, "a Slack"),
    ("npm_", 36, "an npm"),
    ("AKIA", 16, "an AWS"),
];

pub const KEY_FOLDERS: &[&str] = &[
    ".ssh/",
    ".gnupg/",
    ".aws/",
    ".config/gh/",
    ".docker/",
    ".kube/",
    "Library/Keychains/",
];

pub fn in_key_folder(rel: &str) -> bool {
    let rel = rel.to_lowercase();
    KEY_FOLDERS
        .iter()
        .any(|f| rel.starts_with(&f.to_lowercase()))
}

fn token_char(prefix: &str, b: u8) -> bool {
    match prefix {
        "AKIA" => b.is_ascii_uppercase() || b.is_ascii_digit(),
        "github_pat_" => b.is_ascii_alphanumeric() || b == b'_',
        "glpat-" | "xoxb-" | "xoxp-" => b.is_ascii_alphanumeric() || b == b'-' || b == b'_',
        _ => b.is_ascii_alphanumeric(),
    }
}

fn token_in(data: &[u8]) -> Option<&'static str> {
    for (prefix, length, kind) in TOKENS {
        let p = prefix.as_bytes();
        for (at, w) in data.windows(p.len()).enumerate() {
            if w != p || (at > 0 && data[at - 1].is_ascii_alphanumeric()) {
                continue;
            }
            let rest = &data[at + p.len()..];
            let run = rest.iter().take_while(|b| token_char(prefix, **b)).count();
            if run >= *length {
                return Some(kind);
            }
        }
    }
    None
}

pub(crate) fn private_key(data: &[u8]) -> Option<String> {
    let has = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    let found = KEY_MARKERS.iter().any(|m| has(m));
    found.then(|| "looks like a private key".into())
}

fn token(data: &[u8]) -> Option<String> {
    token_in(data).map(|kind| format!("holds what looks like {kind} token"))
}

pub fn key_or_token(data: &[u8]) -> Option<String> {
    private_key(data).or_else(|| token(data))
}

fn from_utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let (pairs, _) = bytes.as_chunks();
    let units: Vec<u16> = pairs.iter().map(|pair| unit(*pair)).collect();
    String::from_utf16_lossy(&units)
}

fn in_text(text: &[u8], deeper: usize) -> Option<String> {
    key_or_token(text).or_else(|| {
        let data = plistutil::data_in_xml(text);
        data.iter().find_map(|data| in_data(data, deeper))
    })
}

fn in_data(data: &[u8], levels: usize) -> Option<String> {
    let Some(deeper) = levels.checked_sub(1) else {
        return key_or_token(data);
    };
    let binary = plistutil::is_binary(data);
    let Some(held) = binary.then(|| plistutil::held_in_binary(data)).flatten() else {
        let as_wide = |unit| in_text(from_utf16(data, unit).as_bytes(), deeper);
        let wide = data
            .contains(&0)
            .then_some([u16::from_le_bytes, u16::from_be_bytes]);
        let wide = || wide.into_iter().flatten().find_map(as_wide);
        return in_text(data, deeper).or_else(wide);
    };
    private_key(data).or_else(|| {
        held.iter().find_map(|held| match held {
            Held::Text(text) => key_or_token(text),
            Held::Wide(text) => key_or_token(from_utf16(text, u16::from_be_bytes).as_bytes()),
            Held::Data(data) => in_data(data, deeper),
        })
    })
}

pub fn key_or_token_in_data(data: &[u8]) -> Option<String> {
    in_data(data, DATA_IN_DATA)
}

pub fn key_or_token_in_value(value: &plist::Value) -> Option<String> {
    match value {
        plist::Value::String(text) => key_or_token(text.as_bytes()),
        plist::Value::Data(data) => key_or_token_in_data(data),
        plist::Value::Array(values) => values.iter().find_map(key_or_token_in_value),
        plist::Value::Dictionary(entries) => entries.iter().find_map(|(name, value)| {
            key_or_token(name.as_bytes()).or_else(|| key_or_token_in_value(value))
        }),
        _ => None,
    }
}

pub fn key_or_token_in_plist(data: &[u8]) -> Option<String> {
    let Some(value) = plistutil::parse(data) else {
        return key_or_token_in_data(data);
    };
    let as_text = match plistutil::is_binary(data) {
        true => private_key(data),
        false => key_or_token(data),
    };
    as_text.or_else(|| key_or_token_in_value(&value))
}

pub fn secret(rel: &str, data: &[u8]) -> Option<String> {
    private_key(data)
        .or_else(|| credentials(rel, data).map(String::from))
        .or_else(|| token(data))
}

pub fn with_mode(sha: String, mode: Option<u32>) -> Val {
    match mode {
        Some(m) => Val::Hash(format!("{sha} {m:o}")),
        None => Val::Hash(sha),
    }
}

pub const UNREADABLE: &str = "file not readable";

pub const LINK_ON_MAC: &str = "symbolic link on this Mac, apply will refuse it";

fn unreadable(ctx: &Ctx, rel: &str, repo: &[u8], (why, note): (Unreadable, String)) -> Entry {
    let hash = with_mode(sha256(repo), declared_mode(ctx, rel));
    Entry {
        id: EntryId::File(rel.to_string()),
        label: format!("~/{rel}"),
        display: None,
        repo: Some(hash),
        mac: None,
        needs_root: false,
        note: Some(note),
        unreadable: Some(why),
        versions: None,
    }
}

fn declared_mode(ctx: &Ctx, rel: &str) -> Option<u32> {
    let mode = ctx
        .desired
        .files_mode
        .get(rel)
        .and_then(|m| parse_mode(m))?;
    Some(match secrets::listed(ctx, rel) {
        true => secrets::private_mode(Some(mode)),
        false => mode,
    })
}

fn marked(sha: String, runs: bool) -> Val {
    if runs {
        Val::Hash(format!("{sha} +x"))
    } else {
        Val::Hash(sha)
    }
}

fn applied_mode(ctx: &Ctx, repo: &Path, target: &Path) -> Option<u32> {
    let bits = ctx.sys.mode_of(repo).unwrap_or(0) & 0o111;
    let had = ctx.sys.mode_of(target).map(|m| m & 0o777);
    if bits != 0 {
        let had = had.unwrap_or(0o644);
        return Some(had | bits & (had >> 2));
    }
    had.filter(|m| m & 0o111 != 0).map(|m| m & !0o111)
}

fn private_parent(ctx: &Ctx, target: &Path) {
    let Some(parent) = target.parent() else {
        return;
    };
    if parent == ctx.home || ctx.sys.exists(parent) {
        return;
    }
    let _ = ctx
        .sys
        .run("mkdir", &["-p", "-m", "700", &parent.to_string_lossy()]);
}

fn link_in_the_way(ctx: &Ctx, id: &str) -> Option<String> {
    match links::way(ctx, id) {
        Way::Shut(link) => Some(format!(
            "{} is a symbolic link; heimr does not write through it, nothing written",
            link.display()
        )),
        Way::Over(to) if !secrets::person(ctx) => Some(format!(
            "it is a link to {}, and heimr puts a file in place of a link only while a user is at this Mac; `heimr apply files {}` in a terminal does that",
            to.leads,
            quoted_home(&format!("~/{id}"))
        )),
        _ => None,
    }
}

fn write_copy(ctx: &Ctx, id: &str) -> Result<Option<String>> {
    let missing = || Ok(Some("missing from the repository".into()));
    let Some(found) = copies::deciding(ctx, id) else {
        return missing();
    };
    if let Some(link) = &found.link {
        return Ok(Some(format!(
            "the copy that decides lies behind the symbolic link {}, nothing written",
            link.display()
        )));
    }
    let Some(data) = ctx.sys.read(&found.path)? else {
        return missing();
    };
    let target = ctx.home.join(id);
    if let Some(why) = link_in_the_way(ctx, id) {
        return Ok(Some(why));
    }
    let listed = secrets::listed(ctx, id);
    let mode = ctx
        .desired
        .files_mode
        .get(id)
        .and_then(|m| parse_mode(m))
        .or_else(|| applied_mode(ctx, &found.path, &target));
    if listed || mode.is_some_and(|m| m & 0o077 == 0) {
        private_parent(ctx, &target);
    }
    if listed {
        let runs = ctx.sys.mode_of(&found.path).unwrap_or(0) & 0o111 != 0;
        return Ok(secrets::write(ctx, id, &data, runs).err());
    }
    if let Err(err) = links::write(ctx, id, &data, mode) {
        return Ok(Some(format!("{err:#}")));
    }
    secrets::forget(ctx, id);
    Ok(None)
}

pub fn exec_mode(ctx: &Ctx, mac: &Path, repo: &Path) -> Option<u32> {
    let held = ctx.sys.mode_of(repo).map(|m| m & 0o777);
    let bits = ctx.sys.mode_of(mac)? & 0o111;
    match held {
        Some(old) if old & 0o111 == bits => None,
        Some(old) => Some(old & !0o111 | bits),
        None => (bits != 0).then_some(0o644 | bits),
    }
}

fn restore(ctx: &Ctx, rel: &str, old: &plist::Value) -> Result<()> {
    let target = ctx.home.join(rel);
    if let Some(leads) = crate::journal::link_part(old) {
        return ctx.sys.link(&target, Path::new(leads));
    }
    let Some((data, mode)) = crate::journal::file_parts(old) else {
        anyhow::bail!("the record holds no file");
    };
    if mode & 0o077 == 0 {
        private_parent(ctx, &target);
    }
    ctx.sys.write(&target, data, Some(mode))
}

fn take_back(ctx: &Ctx, rel: &str, old: Option<&plist::Value>) -> Result<bool> {
    let kept = only_copy::keep_from_undo(ctx, rel, old)?;
    match old {
        None => ctx.sys.remove(&ctx.home.join(rel)).map(|_| ())?,
        Some(old) => restore(ctx, rel, old)?,
    }
    Ok(kept)
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut done = Done::default();
    for p in sel {
        let EntryId::File(rel) = &p.entry.id else {
            continue;
        };
        if !crate::ctx::safe_in_home(rel) {
            anyhow::bail!("{rel:?} is not a path inside the home folder; nothing written");
        }
        if let Some(link) = copies::mac_link(ctx, rel) {
            done.notes.push(format!(
                "{}: {} is a symbolic link; heimr does not write through it, nothing written",
                p.entry.label,
                link.display()
            ));
            continue;
        }
        match take_back(ctx, rel, p.old.as_ref()) {
            Ok(kept) => {
                if kept {
                    done.notes.push(format!(
                        "{}: the version that was on this Mac before the undo is in the Trash, because heimr found no copy like it in the repository or its last commit",
                        p.entry.label
                    ));
                }
                secrets::forget(ctx, rel);
                done.keys.push(p.entry.key());
                done.followups.extend(match p.old.is_some() {
                    true => crate::areas::services::after_write(ctx, rel),
                    false => crate::areas::services::after_removal(ctx, rel),
                });
            }
            Err(why) => done.notes.push(format!("{}: {why:#}", p.entry.label)),
        }
    }
    Ok(done)
}

impl Area for Files {
    fn kind(&self) -> AreaKind {
        AreaKind::Files
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        let mut seen = Seen::open(ctx);
        let sources = copies::sources(ctx)?;
        let copies = sources.iter();
        let copies = copies.map(|(rel, layer)| copies::layer_dir(ctx, layer).join(rel));
        let unmerged = crate::repo::unmerged_among(ctx, &copies.collect::<Vec<_>>());
        for (rel, listed) in sources {
            out.push(match unmerged_entry(ctx, &rel, &unmerged)? {
                Some(entry) => entry,
                None => file_entry(ctx, &mut seen, &rel, &listed)?,
            });
        }
        Ok(out)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        let EntryId::File(id) = &e.id else {
            return "?".into();
        };
        let layer = layer_for(ctx, id, None);
        format!(
            "write ~/{id} from {}/{id}{}{}",
            copies::layer_rel(ctx, &layer),
            secrets::plan_text(ctx, id),
            links::over(ctx, id)
                .map(|l| format!(", in place of {}", l.words()))
                .unwrap_or_default()
        )
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        let mut ordered: Vec<&Entry> = sel.to_vec();
        ordered.sort_by_key(
            |e| !matches!(&e.id, EntryId::File(id) if ctx.desired.files_early.contains(id)),
        );
        for e in ordered {
            let EntryId::File(id) = &e.id else {
                continue;
            };
            let linked = links::over(ctx, id);
            match write_copy(ctx, id)? {
                None => {
                    done.notes.extend(linked.map(|l| {
                        let stays = match l.there {
                            true => ", and that file is still there",
                            false => "",
                        };
                        format!("{} was {}{stays}", e.label, l.words())
                    }));
                    done.keys.push(e.key());
                    done.followups
                        .extend(crate::areas::services::after_write(ctx, id));
                }
                Some(why) => done.notes.push(format!("{}: {why}", e.label)),
            }
        }
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        _doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::File(id) = &e.id else {
            return None;
        };
        Some(layer_for(ctx, id, to))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut run = FilesCapture {
            ctx,
            to,
            done: Done::default(),
        };
        for e in sel {
            let EntryId::File(id) = &e.id else {
                continue;
            };
            run.file(doc, e, id)?;
        }
        Ok(run.done)
    }
}

pub(crate) fn mode_reaches(ctx: &Ctx, layer: &Layer, rel: &str) -> bool {
    let mut layers = ctx.below(layer);
    layers.extend([Layer::Shared, layer.clone()]);
    layers
        .iter()
        .filter_map(|l| ctx.config.raw_layer(l)?.files.as_ref())
        .any(|f| f.mode.contains_key(rel))
}

fn layer_for(ctx: &Ctx, id: &str, to: Option<&Layer>) -> Layer {
    to.cloned()
        .or_else(|| copies::deciding(ctx, id).map(|c| c.layer))
        .unwrap_or(Layer::Shared)
}

fn behind_link(ctx: &Ctx, rel: &str, listed: &Layer, link: &Path) -> Result<Entry> {
    let other = copies::copy_in(ctx, listed, rel);
    let repo = match other.link {
        Some(_) => Vec::new(),
        None => ctx.sys.read(&other.path)?.unwrap_or_default(),
    };
    let note = format!(
        "the copy that decides lies behind the symbolic link {}, {UNREADABLE}",
        link.display()
    );
    Ok(unreadable(ctx, rel, &repo, (Unreadable::Link, note)))
}

fn unmerged_entry(ctx: &Ctx, rel: &str, unmerged: &[PathBuf]) -> Result<Option<Entry>> {
    if unmerged.is_empty() {
        return Ok(None);
    }
    let copy = copies::deciding(ctx, rel).filter(|c| c.link.is_none());
    let Some(copy) = copy.filter(|c| unmerged.contains(&ctx.sys.resolve(&c.path))) else {
        return Ok(None);
    };
    let repo = ctx.sys.read(&copy.path)?.unwrap_or_default();
    let note = format!(
        "Git could not merge {}/{rel}, so heimr leaves it unchanged until that is settled",
        copies::layer_rel(ctx, &copy.layer)
    );
    let why = (Unreadable::Unmerged, note);
    Ok(Some(unreadable(ctx, rel, &repo, why)))
}

fn file_entry(ctx: &Ctx, seen: &mut Seen, rel: &str, listed: &Layer) -> Result<Entry> {
    let copy = copies::deciding(ctx, rel).unwrap_or_else(|| copies::copy_in(ctx, listed, rel));
    if let Some(link) = &copy.link {
        return behind_link(ctx, rel, listed, link);
    }
    let (layer, repo_path) = (copy.layer, copy.path);
    let repo = ctx.sys.read(&repo_path)?.unwrap_or_default();
    let mac = match ctx.sys.read(&ctx.home.join(rel)) {
        Ok(m) => m,
        Err(_) => {
            let mut note = Vec::new();
            if layer != Layer::Shared {
                note.push(format!("from {}", layer.label()));
            }
            note.push(UNREADABLE.to_string());
            let why = (Unreadable::File, note.join(", "));
            return Ok(unreadable(ctx, rel, &repo, why));
        }
    };
    let side = |m: &Vec<u8>| secrets::mac_side(ctx, seen, rel, (&repo, m));
    let content = match mac.as_ref().map(side) {
        Some(Side::Flawed(flaw)) => {
            let at = flaw.at(&format!("{}/{rel}", copies::layer_rel(ctx, &layer)));
            return Ok(unreadable(ctx, rel, &repo, (Unreadable::Repo, at)));
        }
        Some(Side::Compared(value)) => Some(value),
        _ => mac.as_deref().map(sha256),
    };
    let modes = Modes::of(ctx, rel, &repo_path, mac.is_some());
    let mut notes = entry_notes(ctx, rel, &layer, &modes, mac.is_some());
    notes.extend(secrets::mac_note(ctx, rel, &repo, mac.as_deref()));
    Ok(Entry {
        id: EntryId::File(rel.to_string()),
        label: format!("~/{rel}"),
        display: None,
        repo: Some(match modes.want_mode {
            Some(_) => with_mode(sha256(&repo), modes.want_mode),
            None => marked(sha256(&repo), modes.repo_runs),
        }),
        mac: content.map(|sha| match modes.want_mode {
            Some(_) => with_mode(sha, modes.actual),
            None => marked(sha, modes.mac_runs),
        }),
        needs_root: false,
        note: if notes.is_empty() {
            None
        } else {
            Some(notes.join(", "))
        },
        unreadable: None,
        versions: None,
    })
}

pub(crate) fn equals_copy(ctx: &Ctx, rel: &str, layer: &Layer) -> Result<Option<bool>> {
    let entry = file_entry(ctx, &mut Seen::open(ctx), rel, layer)?;
    let same = entry.mac.is_some() && entry.repo_canon() == entry.mac_canon();
    Ok(entry.unreadable.is_none().then_some(same))
}

pub(crate) fn settled(ctx: &Ctx, e: &Entry) -> Option<String> {
    let EntryId::File(rel) = &e.id else {
        return None;
    };
    if !secrets::listed(ctx, rel) {
        return None;
    }
    let fresh = ctx.after_edit().ok()?;
    let layer = layer_for(&fresh, rel, None);
    let now = file_entry(&fresh, &mut Seen::open(&fresh), rel, &layer).ok()?;
    (now.mac_canon() == now.repo_canon()).then(|| now.mac_canon())
}

struct Modes<'a> {
    want: Option<&'a String>,
    want_mode: Option<u32>,
    repo_runs: bool,
    mac_runs: bool,
    actual: Option<u32>,
}

impl<'a> Modes<'a> {
    fn of(ctx: &'a Ctx, rel: &str, repo_path: &Path, has_mac: bool) -> Self {
        let want = ctx.desired.files_mode.get(rel);
        let want_mode = declared_mode(ctx, rel);
        let runs = |p: &Path| ctx.sys.mode_of(p).is_some_and(|m| m & 0o111 != 0);
        let repo_runs = want_mode.is_none() && runs(repo_path);
        let mac_runs = want_mode.is_none() && has_mac && runs(&ctx.home.join(rel));
        let actual = match (has_mac, want_mode) {
            (true, Some(w)) => Some(ctx.sys.mode_of(&ctx.home.join(rel)).unwrap_or(w)),
            _ => None,
        };
        Modes {
            want,
            want_mode,
            repo_runs,
            mac_runs,
            actual,
        }
    }
}

fn entry_notes(ctx: &Ctx, rel: &str, layer: &Layer, modes: &Modes, has_mac: bool) -> Vec<String> {
    let mut notes = Vec::new();
    if let Some(m) = modes.want {
        match (modes.want_mode, modes.actual) {
            (Some(w), Some(a)) if w != a => notes.push(format!("mode {m}, the file has {a:o}")),
            _ => notes.push(format!("mode {m}")),
        }
    }
    if modes.repo_runs && has_mac && !modes.mac_runs {
        notes.push("executable in the repo, not on this Mac".into());
    }
    if modes.mac_runs && !modes.repo_runs {
        notes.push("executable on this Mac, not in the repo".into());
    }
    if *layer != Layer::Shared {
        notes.push(format!("from {}", layer.label()));
    }
    match links::way(ctx, rel) {
        Way::Over(linked) => notes.push(linked.words()),
        Way::Shut(link) if link == ctx.home.join(rel) => notes.push(format!("a {LINK_ON_MAC}")),
        Way::Shut(link) => notes.push(format!("{} is a {LINK_ON_MAC}", link.display())),
        Way::Free => {}
    }
    notes
}

fn safe_mode(ctx: &Ctx, rel: &str, mode: u32) -> u32 {
    match secrets::listed(ctx, rel) {
        true => mode & 0o700,
        false => mode & !UNSAFE_MODE,
    }
}

fn copy_behind_link(ctx: &Ctx, layer: &Layer, id: &str) -> Option<(Layer, std::path::PathBuf)> {
    std::iter::once(layer.clone())
        .chain(ctx.above(layer))
        .map(|l| copies::copy_in(ctx, &l, id))
        .filter(|c| ctx.sys.exists(&c.path))
        .find_map(|c| c.link.map(|link| (c.layer, link)))
}

fn planned_clear(
    ctx: &Ctx,
    layer: &Layer,
    id: &str,
    sha: String,
) -> (Vec<Layer>, crate::layers::Cleared) {
    let declared = ctx.desired.files_mode.contains_key(id);
    let runs = |p: &Path| !declared && ctx.sys.mode_of(p).is_some_and(|m| m & 0o111 != 0);
    let content = |sha: String, p: &Path| match marked(sha, runs(p)) {
        Val::Hash(text) => text,
        other => other.canon(),
    };
    let captured = content(sha, &ctx.home.join(id));
    crate::areas::plan_clear(ctx, layer, &|l| {
        if l == layer {
            return Some(captured.clone());
        }
        let copy = copies::copy_in(ctx, l, id);
        match &copy.link {
            Some(link) => ctx
                .sys
                .exists(&copy.path)
                .then(|| format!("behind {}", link.display())),
            None => {
                let held = ctx.sys.read(&copy.path).ok().flatten()?;
                Some(content(sha256(&held), &copy.path))
            }
        }
    })
}

struct FilesCapture<'a> {
    ctx: &'a Ctx<'a>,
    to: Option<&'a Layer>,
    done: Done,
}

impl FilesCapture<'_> {
    fn file(&mut self, doc: &mut DocumentMut, e: &Entry, id: &str) -> Result<()> {
        let ctx = self.ctx;
        let layer = layer_for(ctx, id, self.to);
        if let Some((l, link)) = copy_behind_link(ctx, &layer, id) {
            self.done.notes.push(format!(
                "{}: the copy in {} lies behind the symbolic link {}, nothing captured",
                e.label,
                l.label(),
                link.display()
            ));
            return Ok(());
        }
        let Some(data) = ctx.sys.read(&ctx.home.join(id))? else {
            self.done.notes.push(format!(
                "{}: missing on this Mac, nothing captured; `heimr files remove {}` stops managing it",
                e.label,
                quoted_home(&e.label)
            ));
            return Ok(());
        };
        let data = match self.stored(e, id, data) {
            Ok(data) => data,
            Err(note) => {
                self.done.notes.push(note);
                return Ok(());
            }
        };
        let (gone, cleared) = planned_clear(ctx, &layer, id, sha256(&data));
        let rel = format!("{}/{}", copies::layer_rel(ctx, &layer), id);
        self.done.writes.push((rel.clone(), data.clone()));
        let want = declared_mode(ctx, id);
        if want.is_none() {
            let target = copies::layer_dir(ctx, &layer).join(id);
            if let Some(m) = exec_mode(ctx, &ctx.home.join(id), &target) {
                self.done.modes.push((rel, m));
            }
        }
        if let (Some(w), Some(a)) = (want, ctx.sys.mode_of(&ctx.home.join(id))) {
            let safe = safe_mode(ctx, id, a);
            if safe != a {
                self.unsafe_mode_note(e, a);
                let kept = ctx.sys.read(&copies::layer_dir(ctx, &layer).join(id))?;
                if w == safe && kept.as_ref() == Some(&data) {
                    self.done.writes.pop();
                    return Ok(());
                }
            }
            let moves = self.to.is_some() && !mode_reaches(ctx, &layer, id);
            if w != safe || moves {
                self.mode(doc, e, &layer, (w, safe))?;
            }
        }
        for l in &gone {
            self.done
                .drop_files
                .push(format!("{}/{}", copies::layer_rel(ctx, l), id));
        }
        crate::areas::file_notes(&mut self.done, &e.label, &layer, &cleared);
        self.done.keys.push(e.key());
        Ok(())
    }

    fn stored(&mut self, e: &Entry, id: &str, data: Vec<u8>) -> Result<Vec<u8>, String> {
        let ctx = self.ctx;
        if secrets::holds(ctx, id) {
            let stored = secrets::captured(ctx, id, &data, self.to)
                .map_err(|why| format!("{}: {why}; nothing captured", e.label))?;
            stored.remember(ctx, id, &data);
            let note = stored.note.map(|note| format!("{}: {note}", e.label));
            self.done.notes.extend(note);
            return Ok(stored.bytes);
        }
        match secret(id, &data) {
            Some(why) => Err(format!(
                "{} {why}, nothing captured; secrets do not belong in the repository, and `heimr files remove {}` stops managing it",
                e.label,
                quoted_home(&e.label)
            )),
            None => Ok(data),
        }
    }

    fn unsafe_mode_note(&mut self, e: &Entry, mode: u32) {
        let EntryId::File(id) = &e.id else {
            return;
        };
        let safe = safe_mode(self.ctx, id, mode);
        let why = match secrets::listed(self.ctx, id) {
            true => "is too open for a file with references",
            false => "lets others write or sets special bits",
        };
        self.done.notes.push(format!(
            "{}: its mode {mode:o} {why}; the repository keeps {safe:o}, and `heimr apply files {}` sets that here",
            e.label,
            quoted_home(&e.label)
        ));
    }

    fn mode(
        &mut self,
        doc: &mut DocumentMut,
        e: &Entry,
        layer: &Layer,
        (w, a): (u32, u32),
    ) -> Result<()> {
        let ctx = self.ctx;
        let EntryId::File(id) = &e.id else {
            return Ok(());
        };
        let has_mode = |t: &dyn toml_edit::TableLike| {
            tomlutil::nested_ref(t, &["files", "mode"])
                .map(|m| m.get(id).is_some())
                .unwrap_or(false)
        };
        let mode_layer =
            self.to
                .cloned()
                .unwrap_or_else(|| match crate::areas::origin(ctx, doc, &has_mode) {
                    Some(o) if ctx.rank(&o) > ctx.rank(layer) => o,
                    _ => layer.clone(),
                });
        let lt = tomlutil::layer_table_mut(doc, &mode_layer, true)
            .ok_or_else(|| anyhow::anyhow!("cannot open layer {}", mode_layer.label()))?;
        let mt = tomlutil::nested_mut(lt, &["files", "mode"], true)
            .ok_or_else(|| anyhow::anyhow!("[files] mode is not a table"))?;
        tomlutil::put(mt, id, toml_edit::value(format!("{a:o}")));
        if let Some(item) = tomlutil::layer_table_mut(doc, &mode_layer, false)
            .and_then(|lt| lt.get_mut("files"))
            .and_then(|f| f.as_table_like_mut())
            .and_then(|f| f.get_mut("mode"))
        {
            tomlutil::tidy_inline(item);
        }
        let cleared = crate::areas::clear_above(ctx, doc, &mode_layer, &e.id, &|t| {
            tomlutil::remove_key(t, &["files", "mode"], id)
        });
        self.done.placed.push((e.key(), mode_layer.clone()));
        self.done.notes.push(format!(
            "{}: mode {a:o} recorded in {}{}",
            e.label,
            mode_layer.label(),
            if w == a {
                String::new()
            } else {
                format!(" (the repo had {w:o})")
            },
        ));
        self.done.notes.extend(crate::areas::layering_notes(
            ctx,
            &format!("{} mode", e.label),
            &mode_layer,
            &cleared,
            &[],
        ));
        Ok(())
    }
}

pub(crate) fn quoted_home(label: &str) -> String {
    match label.strip_prefix("~/") {
        Some(rest) => format!("~/{}", crate::output::shell_quote(rest)),
        None => crate::output::shell_quote(label),
    }
}
