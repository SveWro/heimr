use crate::areas::{Area, AreaKind, Done};
use crate::copies;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::tomlutil::{self, Layer};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::path::Path;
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

pub fn credentials(rel: &str, data: &[u8]) -> Option<&'static str> {
    let has = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    match rel {
        ".netrc" | "_netrc" => Some("holds logins for servers (netrc)"),
        ".git-credentials" => Some("holds Git passwords in clear text"),
        ".pgpass" => Some("holds database passwords"),
        ".aws/credentials" => Some("holds AWS access keys"),
        ".config/gh/hosts.yml" if has(b"oauth_token") => Some("holds a GitHub token"),
        ".docker/config.json" if has(b"\"auth\"") => Some("holds registry logins"),
        ".npmrc" if has(b"_authToken") || has(b"_password") => Some("holds an npm token"),
        ".pypirc" if has(b"password") => Some("holds a PyPI password"),
        _ => None,
    }
}

const KEY_MARKERS: &[&[u8]] = &[b"PRIVATE KEY-----", b"PuTTY-User-Key-File-"];

const TOKENS: &[(&str, usize, &str)] = &[
    ("ghp_", 36, "GitHub"),
    ("gho_", 36, "GitHub"),
    ("ghu_", 36, "GitHub"),
    ("ghs_", 36, "GitHub"),
    ("ghr_", 36, "GitHub"),
    ("github_pat_", 50, "GitHub"),
    ("glpat-", 20, "GitLab"),
    ("xoxb-", 10, "Slack"),
    ("xoxp-", 10, "Slack"),
    ("npm_", 36, "npm"),
    ("AKIA", 16, "AWS"),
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
    KEY_FOLDERS.iter().any(|f| rel.starts_with(f))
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

pub fn secret(rel: &str, data: &[u8]) -> Option<String> {
    let has = |needle: &[u8]| data.windows(needle.len()).any(|w| w == needle);
    if KEY_MARKERS.iter().any(|m| has(m)) {
        return Some("looks like a private key".into());
    }
    if let Some(why) = credentials(rel, data) {
        return Some(why.into());
    }
    token_in(data).map(|kind| format!("holds what looks like a {kind} token"))
}

pub fn with_mode(sha: String, mode: Option<u32>) -> Val {
    match mode {
        Some(m) => Val::Hash(format!("{sha} {m:o}")),
        None => Val::Hash(sha),
    }
}

pub const UNREADABLE: &str = "file not readable";

pub const LINK_ON_MAC: &str = "symbolic link on this Mac, apply will refuse it";

fn unreadable(ctx: &Ctx, rel: &str, repo: &[u8], note: String) -> Entry {
    let hash = with_mode(
        sha256(repo),
        ctx.desired.files_mode.get(rel).and_then(|m| parse_mode(m)),
    );
    Entry {
        id: EntryId::File(rel.to_string()),
        label: format!("~/{rel}"),
        display: None,
        repo: Some(hash),
        mac: None,
        needs_root: false,
        note: Some(note),
        unreadable: Some(Unreadable::File),
        versions: None,
    }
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
    let had = ctx.sys.mode_of(target);
    if bits != 0 {
        return Some(had.unwrap_or(0o644) | bits);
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

pub fn exec_mode(ctx: &Ctx, mac: &Path, repo: &Path) -> Option<u32> {
    let held = ctx.sys.mode_of(repo);
    let bits = ctx.sys.mode_of(mac)? & 0o111;
    match held {
        Some(old) if old & 0o111 == bits => None,
        Some(old) => Some(old & !0o111 | bits),
        None => (bits != 0).then_some(0o644 | bits),
    }
}

impl Area for Files {
    fn kind(&self) -> AreaKind {
        AreaKind::Files
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        for (rel, listed) in copies::sources(ctx)? {
            out.push(file_entry(ctx, &rel, &listed)?);
        }
        Ok(out)
    }

    fn describe(&self, ctx: &Ctx, e: &Entry) -> String {
        let EntryId::File(id) = &e.id else {
            return "?".into();
        };
        let layer = layer_for(ctx, id, None);
        format!(
            "write ~/{} from {}/{}",
            id,
            copies::layer_rel(ctx, &layer),
            id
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
            let found = copies::deciding(ctx, id);
            if let Some(link) = found.as_ref().and_then(|c| c.link.as_ref()) {
                done.notes.push(format!(
                    "{}: the copy that decides lies behind the symbolic link {}, nothing written",
                    e.label,
                    link.display()
                ));
                continue;
            }
            let data = match &found {
                Some(c) => ctx.sys.read(&c.path)?,
                None => None,
            };
            let Some(data) = data else {
                done.notes
                    .push(format!("{}: missing from the repository", e.label));
                continue;
            };
            let target = ctx.home.join(id);
            let mode = ctx
                .desired
                .files_mode
                .get(id)
                .and_then(|m| parse_mode(m))
                .or_else(|| applied_mode(ctx, &found.as_ref()?.path, &target));
            if let Some(link) = copies::mac_link(ctx, id) {
                done.notes.push(format!(
                    "{}: {} is a symbolic link; heimr does not write through it, nothing written",
                    e.label,
                    link.display()
                ));
                continue;
            }
            if mode.is_some_and(|m| m & 0o077 == 0) {
                private_parent(ctx, &target);
            }
            match ctx.sys.write(&target, &data, mode) {
                Ok(()) => done.keys.push(e.key()),
                Err(err) => done.notes.push(format!("{}: {err:#}", e.label)),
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

fn layer_for(ctx: &Ctx, id: &str, to: Option<&Layer>) -> Layer {
    to.cloned()
        .or_else(|| copies::deciding(ctx, id).map(|c| c.layer))
        .unwrap_or(Layer::Shared)
}

fn file_entry(ctx: &Ctx, rel: &str, listed: &Layer) -> Result<Entry> {
    let copy = copies::deciding(ctx, rel).unwrap_or_else(|| copies::copy_in(ctx, listed, rel));
    if let Some(link) = &copy.link {
        let repo = ctx
            .sys
            .read(&copies::copy_in(ctx, listed, rel).path)?
            .unwrap_or_default();
        return Ok(unreadable(
            ctx,
            rel,
            &repo,
            format!(
                "the copy that decides lies behind the symbolic link {}, {UNREADABLE}",
                link.display()
            ),
        ));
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
            return Ok(unreadable(ctx, rel, &repo, note.join(", ")));
        }
    };
    let modes = Modes::of(ctx, rel, &repo_path, mac.is_some());
    let notes = entry_notes(ctx, rel, &layer, &modes, mac.is_some());
    Ok(Entry {
        id: EntryId::File(rel.to_string()),
        label: format!("~/{rel}"),
        display: None,
        repo: Some(match modes.want_mode {
            Some(_) => with_mode(sha256(&repo), modes.want_mode),
            None => marked(sha256(&repo), modes.repo_runs),
        }),
        mac: mac.map(|b| match modes.want_mode {
            Some(_) => with_mode(sha256(&b), modes.actual),
            None => marked(sha256(&b), modes.mac_runs),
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
        let want_mode = want.and_then(|m| parse_mode(m));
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
    match copies::mac_link(ctx, rel) {
        Some(link) if link == ctx.home.join(rel) => notes.push(format!("a {LINK_ON_MAC}")),
        Some(link) => notes.push(format!("{} is a {LINK_ON_MAC}", link.display())),
        None => {}
    }
    notes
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
    captured: String,
) -> (Vec<Layer>, crate::layers::Cleared) {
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
            None => ctx.sys.read(&copy.path).ok().flatten().map(|b| sha256(&b)),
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
        if let Some(why) = secret(id, &data) {
            self.done.notes.push(format!(
                "{} {why}, nothing captured; secrets do not belong in the repository, and `heimr files remove {}` stops managing it",
                e.label,
                quoted_home(&e.label)
            ));
            return Ok(());
        }
        let (gone, cleared) = planned_clear(ctx, &layer, id, sha256(&data));
        let rel = format!("{}/{}", copies::layer_rel(ctx, &layer), id);
        self.done.writes.push((rel.clone(), data.clone()));
        let want = ctx.desired.files_mode.get(id).and_then(|m| parse_mode(m));
        if want.is_none() {
            let target = copies::layer_dir(ctx, &layer).join(id);
            if let Some(m) = exec_mode(ctx, &ctx.home.join(id), &target) {
                self.done.modes.push((rel, m));
            }
        }
        if let (Some(w), Some(a)) = (want, ctx.sys.mode_of(&ctx.home.join(id))) {
            let safe = a & !UNSAFE_MODE;
            if safe != a {
                self.done.notes.push(format!(
                    "{}: its mode {a:o} lets others write or sets special bits; heimr records {safe:o}, and heimr apply sets that here",
                    e.label
                ));
            }
            if w != safe {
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
            "{}: mode {a:o} recorded in {} (the repo had {w:o})",
            e.label,
            mode_layer.label(),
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

pub fn quoted_home(label: &str) -> String {
    let rest = label.strip_prefix("~/").unwrap_or(label);
    let quoted = crate::output::shell_quote(rest);
    if quoted == rest {
        label.to_string()
    } else {
        format!("~/{quoted}")
    }
}
