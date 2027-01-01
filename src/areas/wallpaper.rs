use crate::areas::files::sha256;
use crate::areas::{self, Area, AreaKind, Done, FollowUp, PutBack};
use crate::config::Wallpaper;
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::system::System;
use crate::tomlutil::{self, Layer};
use crate::unicode::{composed, same};
use anyhow::{anyhow, bail, Result};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, InlineTable, TableLike, Value};

pub struct WallpaperArea;

pub const SYSTEM_DIR: &str = "/System/Library/Desktop Pictures";
const GET_PICTURES: &str = "set out to {}\ntell application \"System Events\"\n\trepeat with d in desktops\n\t\tset shown to picture of d\n\t\tif shown is missing value then\n\t\t\tset end of out to \"a wallpaper of macOS\"\n\t\telse\n\t\t\ttry\n\t\t\t\tset end of out to POSIX path of (picture of d)\n\t\t\ton error\n\t\t\t\tset end of out to shown as text\n\t\t\tend try\n\t\tend if\n\tend repeat\nend tell\nset AppleScript's text item delimiters to linefeed\nreturn out as text";

pub const SOURCES: [&str; 4] = ["file", "url", "system", "path"];

pub const NO_PICTURE: &str = "a wallpaper of macOS";

const IMAGE_EXTENSIONS: [&str; 10] = [
    "heic", "heif", "jpg", "jpeg", "png", "tif", "tiff", "gif", "bmp", "webp",
];

const LARGEST_MB: u64 = 500;
const CURL_TOO_LARGE: i32 = 63;

const DEFAULT_DIR: &str = "Pictures/heimr";

const HEIF_BRANDS: [&[u8]; 10] = [
    b"heic", b"heix", b"hevc", b"hevx", b"heim", b"heis", b"hevm", b"hevs", b"mif1", b"msf1",
];

const SPACE_STORES: [&str; 2] = [
    "Library/Application Support/com.apple.wallpaper/Store/Index.plist",
    "Library/Application Support/Dock/desktoppicture.db",
];

fn settled(ctx: &Ctx, path: &Path) -> PathBuf {
    let mut existing = path.to_path_buf();
    let mut missing = Vec::new();
    while !ctx.sys.exists(&existing) {
        match existing.file_name() {
            Some(name) => missing.push(name.to_os_string()),
            None => break,
        }
        existing.pop();
    }
    let mut out = ctx.sys.resolve(&existing);
    for name in missing.iter().rev() {
        out.push(name);
    }
    out
}

fn within(path: &Path, base: &Path) -> bool {
    let folded = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let (path, base) = (folded(path), folded(base));
    path.len() >= base.len() && path[..base.len()] == base[..]
}

pub fn check_store_dir(home: &Path, dir: &Path) -> Result<()> {
    if !dir.is_absolute() || !dir.starts_with(home) {
        bail!(
            "wallpaper_dir {} must be a folder inside the home folder",
            dir.display()
        );
    }
    if within(dir, &home.join("Library")) || dir == home {
        bail!(
            "wallpaper_dir {} is not allowed; use a folder such as ~/Pictures/heimr",
            dir.display()
        );
    }
    if dir
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("wallpaper_dir {} must not contain ..", dir.display());
    }
    let hidden = dir
        .strip_prefix(home)
        .map(|rest| {
            rest.components()
                .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
        })
        .unwrap_or(true);
    if hidden {
        bail!(
            "wallpaper_dir {} is a hidden folder, where programs keep their settings; use a folder such as ~/Pictures/heimr",
            dir.display()
        );
    }
    Ok(())
}

fn store_dir(ctx: &Ctx) -> Result<PathBuf> {
    let dir = match &ctx.config.root.settings.wallpaper_dir {
        Some(d) => ctx.expand_home(d),
        None => ctx.home.join(DEFAULT_DIR),
    };
    check_store_dir(&ctx.home, &dir)?;
    let settled = settled(ctx, &dir);
    let repo = ctx.sys.resolve(&ctx.repo);
    if within(&dir, &ctx.repo) || within(&dir, &repo) || within(&settled, &repo) {
        bail!(
            "wallpaper_dir {} is inside the repository; use a folder such as ~/Pictures/heimr",
            dir.display()
        );
    }
    Ok(dir)
}

pub fn writes_elsewhere(ctx: &Ctx) -> bool {
    let Some(w) = &ctx.desired.wallpaper else {
        return false;
    };
    matches!(w.source.as_str(), "url" | "file")
        && store_dir(ctx).map_or(true, |d| d != ctx.home.join(DEFAULT_DIR))
}

fn real_folders(ctx: &Ctx, path: &Path) -> Result<()> {
    let Ok(rest) = path.strip_prefix(&ctx.home) else {
        bail!("{} is not inside the home folder", path.display());
    };
    if let Some(at) = crate::copies::mac_link(ctx, &rest.to_string_lossy()) {
        bail!(
            "{} is a symbolic link; heimr writes pictures only into real folders",
            at.display()
        );
    }
    Ok(())
}

fn picture(bytes: &[u8]) -> bool {
    let at = |offset: usize, magic: &[u8]| bytes.get(offset..offset + magic.len()) == Some(magic);
    let word = |offset: usize, big: bool| -> Option<u32> {
        let b: [u8; 4] = bytes.get(offset..offset + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        })
    };
    let binary = |from: usize, to: usize| {
        bytes.get(from..to).is_some_and(|b| {
            b.iter()
                .any(|c| *c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r'))
        })
    };
    at(0, b"\xFF\xD8\xFF")
        || at(0, b"\x89PNG\r\n\x1a\n")
        || ((at(0, b"GIF87a") || at(0, b"GIF89a")) && binary(6, 13))
        || at(0, b"II*\0")
        || at(0, b"MM\0*")
        || (at(0, b"BM") && matches!(word(14, false), Some(12 | 40 | 52 | 56 | 64 | 108 | 124)))
        || (at(0, b"RIFF")
            && at(8, b"WEBP")
            && word(4, false).is_some_and(|n| n as usize + 8 <= bytes.len()))
        || (word(0, true).is_some_and(|n| (8..=4096).contains(&n))
            && at(4, b"ftyp")
            && HEIF_BRANDS.iter().any(|brand| at(8, brand)))
}

fn stored(ctx: &Ctx, source: &str, target: &Path, bytes: &[u8]) -> Result<()> {
    if !picture(bytes) {
        bail!("the content of {source} is not a heic, jpg, png, tiff, gif, bmp or webp picture, so heimr does not copy it");
    }
    real_folders(ctx, target)?;
    ctx.sys.write(target, bytes, Some(0o644))
}

fn basename(s: &str) -> String {
    s.rsplit('/')
        .next()
        .unwrap_or(s)
        .chars()
        .map(|c| {
            if c == '"' || c == '\\' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

pub fn is_image_name(name: &str) -> bool {
    name.rsplit_once('.')
        .map(|(stem, ext)| {
            !stem.is_empty() && IMAGE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str())
        })
        .unwrap_or(false)
}

fn url_name(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn wanted_sum(w: &Wallpaper) -> Option<String> {
    w.sha256.as_deref().map(|s| s.trim().to_ascii_lowercase())
}

fn stored_name(text: &str) -> Result<String> {
    let name = basename(text);
    if !is_image_name(&name) {
        bail!("wallpaper: {name:?} is not an image file (heic, jpg, png, tiff, gif, bmp, webp)");
    }
    Ok(name)
}

fn free_name(ctx: &Ctx, name: &str, want: Option<&str>) -> Result<PathBuf> {
    let dir = store_dir(ctx)?;
    let plain = dir.join(name);
    let Some(want) = want else {
        return Ok(plain);
    };
    match ctx.sys.read(&plain) {
        Ok(None) => Ok(plain),
        Ok(Some(bytes)) if sha256(&bytes) == want => Ok(plain),
        _ => {
            let short: String = want.chars().take(8).collect();
            Ok(dir.join(match name.rsplit_once('.') {
                Some((stem, ext)) => format!("{stem}.{short}.{ext}"),
                None => format!("{name}.{short}"),
            }))
        }
    }
}

fn tagged(name: &str) -> Option<(&str, &str, &str)> {
    let (rest, ext) = name.rsplit_once('.')?;
    let (stem, tag) = rest.rsplit_once('.')?;
    (tag.len() == 8 && tag.chars().all(|c| c.is_ascii_hexdigit())).then_some((stem, tag, ext))
}

fn space_stores(ctx: &Ctx) -> Option<Vec<u8>> {
    let mut read = Vec::new();
    for rel in SPACE_STORES {
        read.extend(ctx.sys.read(&ctx.home.join(rel)).ok()?);
    }
    (!read.is_empty()).then(|| read.concat())
}

fn mentions(store: &[u8], text: &str) -> bool {
    let wide: Vec<u8> = text.bytes().flat_map(|b| [0, b]).collect();
    [text.as_bytes(), wide.as_slice()]
        .iter()
        .any(|n| store.windows(n.len()).any(|w| w == *n))
}

fn tidy_old_copies(ctx: &Ctx, w: &Wallpaper, shown: &Path) {
    if !matches!(w.source.as_str(), "url" | "file") {
        return;
    }
    let Ok(dir) = store_dir(ctx) else {
        return;
    };
    if real_folders(ctx, &dir).is_err() {
        return;
    }
    let Some(name) = shown
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|_| shown.parent() == Some(dir.as_path()))
    else {
        return;
    };
    let own = ctx.config.root.settings.wallpaper_dir.is_none();
    let Some((stem, tag, ext)) = name_parts(name, own) else {
        return;
    };
    let Some(spaces) = space_stores(ctx) else {
        return;
    };
    let Some(mut in_use) = current(ctx.sys) else {
        return;
    };
    in_use.extend(crate::journal::pictures(ctx));
    let Ok(entries) = ctx.sys.list_dir(&dir) else {
        return;
    };
    for path in entries {
        let Some(other) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path == shown || in_use.iter().any(|p| same(p, &path.to_string_lossy())) {
            continue;
        }
        let Some((s, t, e)) = tagged(other) else {
            continue;
        };
        if s != stem || e != ext || Some(t) == tag || mentions(&spaces, &format!(".{t}.")) {
            continue;
        }
        if let Ok(Some(bytes)) = ctx.sys.read(&path) {
            if sha256(&bytes).starts_with(t) {
                trash_copy(ctx, &path);
            }
        }
    }
}

fn name_parts(name: &str, own: bool) -> Option<(&str, Option<&str>, &str)> {
    match tagged(name) {
        Some((s, t, e)) => Some((s, Some(t), e)),
        None if own => name.rsplit_once('.').map(|(s, e)| (s, None, e)),
        None => None,
    }
}

fn trash_copy(ctx: &Ctx, path: &Path) {
    let moved = ctx
        .sys
        .run("/usr/bin/trash", &["-s", &path.to_string_lossy()]);
    if !moved.as_ref().is_ok_and(|o| o.ok()) {
        crate::ui::warn(&format!(
            "{} remains, because it could not be moved to the Trash",
            path.display()
        ));
    }
}

pub fn target(ctx: &Ctx, w: &Wallpaper) -> Result<PathBuf> {
    if matches!(w.source.as_str(), "url" | "file") {
        store_dir(ctx)?;
    }
    Ok(match w.source.as_str() {
        "url" => free_name(
            ctx,
            &stored_name(url_name(
                w.url
                    .as_deref()
                    .ok_or_else(|| anyhow!("wallpaper: url missing"))?,
            ))?,
            wanted_sum(w).as_deref(),
        )?,
        "file" => {
            let rel = w
                .path
                .as_deref()
                .ok_or_else(|| anyhow!("wallpaper: path missing"))?;
            if !crate::ctx::safe_rel(rel) {
                bail!("wallpaper: {rel:?} is not a file inside the repository");
            }
            if let Some(link) = crate::copies::repo_link(ctx, rel) {
                bail!(
                    "wallpaper: {rel:?} lies behind the symbolic link {}",
                    link.display()
                );
            }
            let name = stored_name(rel)?;
            let want = ctx.sys.read(&ctx.repo.join(rel))?.map(|b| sha256(&b));
            free_name(ctx, &name, want.as_deref())?
        }
        "system" | "path" => ctx.expand_home(
            w.path
                .as_deref()
                .ok_or_else(|| anyhow!("wallpaper: path missing"))?,
        ),
        other => bail!("wallpaper: unknown source {other:?} (url, file, system or path)"),
    })
}

fn tidy(text: &str) -> Vec<String> {
    let mut v: Vec<String> = text
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn current_cli(sys: &dyn System) -> Option<Vec<String>> {
    match sys.run("wallpaper", &["get"]) {
        Ok(o) if o.ok() => Some(tidy(&o.stdout_str())),
        _ => None,
    }
}

pub fn current(sys: &dyn System) -> Option<Vec<String>> {
    current_cli(sys)
        .or_else(
            || match sys.run_timeout("osascript", &["-e", GET_PICTURES], 30) {
                Ok(o) if o.ok() => Some(tidy(&o.stdout_str())),
                _ => None,
            },
        )
        .filter(|pictures| !pictures.is_empty())
}

fn set_picture(sys: &dyn System, path: &Path) -> Result<()> {
    let p = path.to_string_lossy();
    if p.chars().any(char::is_control) {
        bail!("the picture path {p:?} contains control characters");
    }
    for _ in 0..3 {
        set_once(sys, &p)?;
        wait_until_shown(sys, &p);
        if !keeps_its_own(sys) {
            return Ok(());
        }
        sys.pause(1000);
    }
    bail!("macOS kept its own wallpaper; choose any picture once in System Settings under Wallpaper, then apply again")
}

fn wait_until_shown(sys: &dyn System, p: &str) {
    for _ in 0..8 {
        match current(sys) {
            Some(shown) if shown.iter().all(|s| same(s, p) || s == NO_PICTURE) => return,
            Some(_) => sys.pause(250),
            None => return,
        }
    }
}

fn keeps_its_own(sys: &dyn System) -> bool {
    current(sys).is_some_and(|shown| shown.iter().any(|s| s == NO_PICTURE))
}

fn set_once(sys: &dyn System, p: &str) -> Result<()> {
    if let Ok(o) = sys.run(
        "wallpaper",
        &["set", "--screen", "all", "--scale", "fill", p],
    ) {
        if o.ok() {
            return Ok(());
        }
    }
    let script = format!(
        "tell application \"System Events\" to tell every desktop to set picture to POSIX file \"{}\"",
        p.replace('\\', "\\\\").replace('"', "\\\"")
    );
    if let Err(why) = areas::system_events(sys, &script) {
        bail!("neither `wallpaper set` nor System Events could set the picture: {why}");
    }
    Ok(())
}

fn download(ctx: &Ctx, url: &str) -> Result<std::path::PathBuf> {
    let tmp = ctx.sys.temp_file("wallpaper.download", b"", 0o600)?;
    let spinner = crate::ui::Spinner::start(&format!("downloading {url}"));
    let o = ctx.sys.run(
        "curl",
        &[
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            "600",
            "--max-filesize",
            &(LARGEST_MB * 1_000_000).to_string(),
            "-o",
            &tmp.to_string_lossy(),
            url,
        ],
    );
    spinner.stop();
    let o = o?;
    if !o.ok() {
        let _ = ctx.sys.remove(&tmp);
        if o.code == CURL_TOO_LARGE {
            bail!("the picture at {url} is larger than {LARGEST_MB} MB, so heimr does not download it");
        }
        bail!("download of {url} failed: {}", o.stderr.trim());
    }
    Ok(tmp)
}

fn ensure_file(ctx: &Ctx, w: &Wallpaper, target: &Path) -> Result<()> {
    match w.source.as_str() {
        "url" => {
            let url = w.url.as_deref().unwrap_or_default();
            if !url.starts_with("https://") {
                bail!("the wallpaper url {url:?} is not https; heimr downloads pictures over https only");
            }
            let Some(want) = wanted_sum(w) else {
                bail!("the wallpaper url {url} has no sha256, so heimr cannot detect a changed picture; add sha256 to the entry");
            };
            if let Some(bytes) = ctx.sys.read(target)? {
                if want == sha256(&bytes) {
                    return Ok(());
                }
            }
            let tmp = download(ctx, url)?;
            let bytes = ctx.sys.read(&tmp)?;
            let _ = ctx.sys.remove(&tmp);
            let bytes = bytes.ok_or_else(|| anyhow!("download vanished"))?;
            let got = sha256(&bytes);
            if got != want {
                bail!("checksum of {url} is {got}, expected {want}");
            }
            stored(ctx, url, target, &bytes)
        }
        "file" => {
            let rel = w.path.as_deref().unwrap_or_default();
            if !crate::ctx::safe_rel(rel) || crate::copies::repo_link(ctx, rel).is_some() {
                bail!("wallpaper: {rel:?} is not a plain file inside the repository");
            }
            let bytes = ctx
                .sys
                .read(&ctx.repo.join(rel))?
                .ok_or_else(|| anyhow!("{rel} is missing from the repository"))?;
            if ctx.sys.read(target)?.as_deref() != Some(bytes.as_slice()) {
                stored(ctx, rel, target, &bytes)?;
            }
            Ok(())
        }
        _ => {
            if !ctx.sys.exists(target) {
                bail!("{} does not exist on this Mac", target.display());
            }
            Ok(())
        }
    }
}

fn has_wallpaper(t: &dyn TableLike) -> bool {
    t.contains_key("wallpaper")
}

fn picture_entry(repo: Option<Val>, mac: Option<Val>) -> Entry {
    Entry {
        id: EntryId::Wallpaper,
        label: "desktop picture".into(),
        display: None,
        repo,
        mac,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

fn unread(repo: Option<Val>) -> Entry {
    Entry {
        note: Some("the desktop picture could not be read".into()),
        unreadable: Some(Unreadable::Setting),
        ..picture_entry(repo, None)
    }
}

fn only_here(mac: Option<Vec<String>>) -> Vec<Entry> {
    mac.filter(|m| !m.is_empty())
        .map(|mac| picture_entry(None, Some(Val::List(mac))))
        .into_iter()
        .collect()
}

fn visible_spaces() -> FollowUp {
    FollowUp::Note(
        "The picture is set on the visible Spaces; other Spaces keep theirs unless \"Show on all Spaces\" is on.".into(),
    )
}

pub fn earlier_picture(ctx: &Ctx, old: Option<&plist::Value>) -> Result<PathBuf, String> {
    let shown: Vec<&str> = old
        .and_then(plist::Value::as_array)
        .map(|a| a.iter().filter_map(plist::Value::as_string).collect())
        .unwrap_or_default();
    let [one] = shown[..] else {
        return Err("the screens showed different pictures, and heimr sets one for all".into());
    };
    let path = PathBuf::from(one);
    if one == NO_PICTURE || !path.is_absolute() {
        return Err("macOS showed a wallpaper of its own, which heimr cannot set".into());
    }
    if !ctx.sys.exists(&path) {
        return Err(format!("the earlier picture {one} is no longer there"));
    }
    Ok(path)
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut done = Done::default();
    for p in sel {
        match earlier_picture(ctx, p.old.as_ref()) {
            Ok(path) => {
                set_picture(ctx.sys, &path)?;
                done.keys.push(p.entry.key());
                done.followups.push(visible_spaces());
            }
            Err(why) => done.notes.push(format!("{}: {why}", p.entry.label)),
        }
    }
    Ok(done)
}

impl Area for WallpaperArea {
    fn kind(&self) -> AreaKind {
        AreaKind::Wallpaper
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        if ctx.desired.wallpaper.is_some() {
            return Vec::new();
        }
        match current(ctx.sys) {
            Some(mac) => only_here(Some(mac)),
            None => vec![unread(None)],
        }
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let Some(w) = &ctx.desired.wallpaper else {
            return Ok(only_here(current_cli(ctx.sys)));
        };
        let t = target(ctx, w)?;
        let wanted = Val::List(vec![composed(&t.to_string_lossy())]);
        let Some(mut mac) = current(ctx.sys) else {
            return Ok(vec![unread(Some(wanted))]);
        };
        let reference = match w.source.as_str() {
            "file" => w
                .path
                .as_deref()
                .and_then(|rel| ctx.sys.read(&ctx.repo.join(rel)).ok().flatten()),
            "url" => ctx.sys.read(&t).ok().flatten(),
            _ => None,
        };
        if let Some(reference) = reference {
            let shown = t.to_string_lossy().into_owned();
            for p in mac.iter_mut() {
                if Path::new(p) != t.as_path()
                    && ctx.sys.read(Path::new(p)).ok().flatten().as_deref() == Some(&reference[..])
                {
                    *p = shown.clone();
                }
            }
        }
        let mut mac: Vec<String> = mac.iter().map(|p| composed(p)).collect();
        mac.sort();
        mac.dedup();
        Ok(vec![Entry {
            note: w.title.clone(),
            ..picture_entry(Some(wanted), Some(Val::List(mac)))
        }])
    }

    fn describe(&self, ctx: &Ctx, _e: &Entry) -> String {
        let Some(w) = &ctx.desired.wallpaper else {
            return "?".into();
        };
        let t = target(ctx, w)
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        match w.source.as_str() {
            "url" => format!(
                "download {} (sha256 checked) to {t}, set on all screens",
                w.url.as_deref().unwrap_or("")
            ),
            "file" => format!(
                "copy {} to {t}, set on all screens",
                w.path.as_deref().unwrap_or("")
            ),
            _ => format!("set {t} on all screens"),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        let (Some(w), Some(e)) = (&ctx.desired.wallpaper, sel.first()) else {
            return Ok(done);
        };
        let t = target(ctx, w)?;
        ensure_file(ctx, w, &t)?;
        set_picture(ctx.sys, &t)?;
        tidy_old_copies(ctx, w, &t);
        done.keys.push(e.key());
        done.followups.push(visible_spaces());
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        _e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        Some(areas::place(ctx, doc, to, &has_wallpaper))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        let Some(e) = sel.first() else {
            return Ok(done);
        };
        let Some(Val::List(shown)) = &e.mac else {
            return Ok(done);
        };
        let real = current(ctx.sys).unwrap_or_default();
        let paths: &Vec<String> = if real.is_empty() { shown } else { &real };
        let Some(path) = paths.first() else {
            done.notes
                .push("wallpaper: no screen reported a picture".into());
            return Ok(done);
        };
        if paths.len() > 1 {
            done.notes
                .push(format!("wallpaper: screens differ, taking {path}"));
        }
        if path == NO_PICTURE {
            done.notes.push("wallpaper: macOS shows one of its own wallpapers and names no picture file for it, so there is nothing to record".into());
            return Ok(done);
        }
        let layer = areas::place(ctx, doc, to, &has_wallpaper);
        let Some(t) = wallpaper_fields(ctx, doc, &layer, path, &mut done)? else {
            done.notes.push(format!(
                "wallpaper: macOS names {path}, but that file is no longer there, so there is nothing to record"
            ));
            return Ok(done);
        };
        let lt = tomlutil::layer_table_mut(doc, &layer, true)
            .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
        tomlutil::put_fields(lt, "wallpaper", t);
        let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
            t.remove("wallpaper").is_some()
        });
        let others = areas::elsewhere(ctx, doc, &has_wallpaper);
        done.notes.extend(areas::layering_notes(
            ctx, &e.label, &layer, &cleared, &others,
        ));
        done.keys.push(e.key());
        Ok(done)
    }
}

pub struct Named {
    pub fields: InlineTable,
    pub file: Option<(String, Vec<u8>)>,
}

pub fn from_command(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    (source, given, sha256): (&str, &str, Option<&str>),
) -> Result<Named> {
    if given.is_empty() || given.chars().any(char::is_control) {
        return Err(crate::ui::wrong_use(format!(
            "{given:?} is not the name or address of a picture"
        )));
    }
    let mut w = Wallpaper {
        source: source.to_string(),
        ..Wallpaper::default()
    };
    let mut file = None;
    match source {
        "file" => {
            let (rel, bytes) = picture_file(ctx, doc, layer, given)?;
            file = bytes.map(|bytes| (rel.clone(), bytes));
            w.path = Some(rel);
        }
        "url" => {
            let Some(sum) = sha256 else {
                return Err(crate::ui::wrong_use(
                    "a picture from the web needs --sha256, so that heimr notices when another file is there; `shasum -a 256 picture.jpg` prints it",
                ));
            };
            w.url = Some(given.to_string());
            w.sha256 = Some(sum.trim().to_ascii_lowercase());
        }
        "system" => w.path = Some(system_path(given)?),
        _ => w.path = Some(portable(ctx, &on_this_mac(ctx, given)?)),
    }
    if file.is_none() {
        let problems = crate::commands::wallpaper_problems(ctx, &layer.label(), &w);
        if let Some(why) = problems.first() {
            return Err(crate::ui::wrong_use(why.clone()));
        }
    }
    if matches!(source, "system" | "path") {
        let shown = ctx.expand_home(w.path.as_deref().unwrap_or(given));
        if !ctx.sys.exists(&shown) {
            crate::ui::note(&format!("{} does not exist on this Mac", shown.display()));
        }
    }
    let mut fields = InlineTable::new();
    fields.insert("source", Value::from(source));
    for (key, value) in [("path", w.path), ("url", w.url), ("sha256", w.sha256)] {
        if let Some(value) = value {
            fields.insert(key, Value::from(value));
        }
    }
    Ok(Named { fields, file })
}

fn on_this_mac(ctx: &Ctx, given: &str) -> Result<PathBuf> {
    let path = ctx.expand_home(given);
    if path.is_absolute() {
        return Ok(path);
    }
    let here = std::env::current_dir().map(|d| d.join(&path));
    here.map_err(|_| {
        anyhow!(
            "{given:?} is not a full path, and heimr cannot determine which folder it starts from"
        )
    })
}

fn portable(ctx: &Ctx, path: &Path) -> String {
    match path.strip_prefix(&ctx.home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn system_path(given: &str) -> Result<String> {
    let path = if given.starts_with('/') {
        given.to_string()
    } else {
        format!("{SYSTEM_DIR}/{given}")
    };
    let inside = Path::new(&path)
        .strip_prefix(SYSTEM_DIR)
        .is_ok_and(|rest| crate::ctx::safe_rel(&rest.to_string_lossy()));
    if !inside {
        return Err(crate::ui::wrong_use(format!(
            "{given:?} is not in {SYSTEM_DIR}, where macOS keeps its pictures; for any other picture use `heimr set wallpaper file`"
        )));
    }
    Ok(path)
}

fn picture_file(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    given: &str,
) -> Result<(String, Option<Vec<u8>>)> {
    let in_repo = |rel: &str| crate::ctx::safe_rel(rel) && ctx.sys.exists(&ctx.repo.join(rel));
    if in_repo(given) {
        return Ok((areas::norm_rel(given), None));
    }
    let path = on_this_mac(ctx, given)?;
    if let Ok(rel) = path.strip_prefix(&ctx.repo) {
        let rel = rel.to_string_lossy();
        if in_repo(&rel) {
            return Ok((areas::norm_rel(&rel), None));
        }
    }
    if path.starts_with(SYSTEM_DIR) {
        return Err(crate::ui::wrong_use(format!(
            "{} comes with macOS, so the repository needs no copy; `heimr set wallpaper system {}` names it",
            path.display(),
            crate::output::shell_quote(&path.to_string_lossy())
        )));
    }
    let shown = path.to_string_lossy();
    let bytes = ctx
        .sys
        .read(&path)?
        .ok_or_else(|| crate::ui::not_found(format!("{shown} does not exist")))?;
    if !is_image_name(&basename(&shown)) || !picture(&bytes) {
        return Err(crate::ui::wrong_use(format!(
            "{shown} is not a kind of picture heimr stores in the repository (heic, jpg, png, tiff, gif, bmp, webp)"
        )));
    }
    let max = largest_in_repo(ctx);
    if bytes.len() as u64 > max {
        return Err(crate::ui::wrong_use(format!(
            "{shown} is larger than the {max} bytes a picture in the repository may have; `heimr set wallpaper path {0}` only notes where it is, `heimr set wallpaper url <address> --sha256 <sum>` has every Mac fetch it, and wallpaper_max_repo_size under [settings] changes the limit",
            crate::output::shell_quote(given)
        )));
    }
    let mut rel = picture_name(ctx, doc, layer, &shown, &bytes)?;
    if other_picture(ctx, &rel, &bytes)? {
        rel = format!("files/wallpaper/{}.{}", sha256(&bytes), extension(&shown));
    }
    let stored = Wallpaper {
        source: "file".to_string(),
        path: Some(rel.clone()),
        ..Wallpaper::default()
    };
    target(ctx, &stored)?;
    Ok((rel, Some(bytes)))
}

fn other_picture(ctx: &Ctx, rel: &str, bytes: &[u8]) -> Result<bool> {
    let there = ctx.sys.read(&ctx.repo.join(rel))?;
    Ok(there.is_some_and(|there| there != bytes))
}

fn extension(path: &str) -> &str {
    path.rsplit_once('.').map_or("", |(_, extension)| extension)
}

pub fn keep_in_repo(ctx: &Ctx, rel: &str, bytes: &[u8]) -> Result<()> {
    let at = ctx.repo.join(rel);
    if ctx.sys.read(&at)?.as_deref() == Some(bytes) {
        return Ok(());
    }
    ctx.sys.write(&at, bytes, None)?;
    crate::ui::note(&format!("the picture is now in the repository as {rel}"));
    Ok(())
}

fn largest_in_repo(ctx: &Ctx) -> u64 {
    let settings = &ctx.config.root.settings;
    settings.wallpaper_max_repo_size.unwrap_or(5 * 1024 * 1024)
}

fn wallpaper_fields(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    path: &str,
    done: &mut Done,
) -> Result<Option<InlineTable>> {
    let mut t = InlineTable::new();
    if path.starts_with(SYSTEM_DIR) {
        t.insert("source", Value::from("system"));
        t.insert("path", Value::from(path));
        return Ok(Some(t));
    }
    let max = largest_in_repo(ctx);
    let Some(bytes) = ctx.sys.read(Path::new(path))? else {
        return Ok(None);
    };
    let storable = is_image_name(&basename(path)) && picture(&bytes);
    if storable && (bytes.len() as u64) <= max {
        let rel = picture_name(ctx, doc, layer, path, &bytes)?;
        done.writes.push((rel.clone(), bytes));
        t.insert("source", Value::from("file"));
        t.insert("path", Value::from(rel.as_str()));
        return Ok(Some(t));
    }
    let portable = portable(ctx, Path::new(path));
    t.insert("source", Value::from("path"));
    t.insert("path", Value::from(portable.as_str()));
    done.notes.push(if storable {
        format!(
            "wallpaper: {path} is larger than {} bytes, stored as a path; add a url with sha256 to make it portable",
            max
        )
    } else {
        format!(
            "wallpaper: {path} is not a kind of picture heimr stores in the repository (heic, jpg, png, tiff, gif, bmp, webp), stored as a path"
        )
    });
    Ok(Some(t))
}

fn picture_name(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    path: &str,
    bytes: &[u8],
) -> Result<String> {
    let plain = format!("files/wallpaper/{}", basename(path));
    let digest = sha256(bytes);
    let hashed = match plain.rsplit_once('.') {
        Some((s, e)) => format!("{s}.{}.{e}", &digest[..8]),
        None => format!("{plain}.{}", &digest[..8]),
    };
    let mut names = vec![plain.clone()];
    if layer.file_tag().is_some() {
        names.push(areas::tagged_path(&plain, layer));
    }
    names.push(hashed);
    let mut found = Vec::new();
    for name in &names {
        found.push(ctx.sys.read(&ctx.repo.join(name))?);
    }
    let same = names
        .iter()
        .zip(&found)
        .find(|(_, f)| f.as_deref() == Some(bytes));
    let free = names.iter().zip(&found).find(|(name, f)| {
        f.is_none()
            || areas::pointing(doc, &["wallpaper"], "path", name)
                .iter()
                .all(|l| l == layer)
    });
    let rel = same.or(free).map(|(name, _)| name.clone());
    Ok(
        rel.unwrap_or_else(|| match basename(path).rsplit_once('.') {
            Some((_, ext)) => format!("files/wallpaper/{digest}.{ext}"),
            None => format!("files/wallpaper/{digest}"),
        }),
    )
}
