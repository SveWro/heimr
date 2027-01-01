use crate::areas::defaults::{read_domain, try_read_domain, UNREADABLE};
use crate::areas::{self, Area, AreaKind, Done, PutBack};
use crate::ctx::Ctx;
use crate::model::{DockSide, Entry, EntryId, Unreadable, Val};
use crate::output::shell_quote;
use crate::plistutil;
use crate::system::System;
use crate::tomlutil::{self, Layer};
use crate::unicode::composed;
use anyhow::{anyhow, bail, Result};
use plist::{Dictionary, Value};
use std::path::Path;
use toml_edit::{DocumentMut, Item, TableLike};

pub struct Dock;
pub const DOMAIN: &str = "com.apple.dock";

const NOT_SETTLED: &str =
    "the Dock has not settled on the new list; check `heimr status dock` in a moment";
pub const SKIPPED: &str = "not on this Mac, skipped: ";

pub fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(b) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn url_to_path(url: &str) -> String {
    let s = url.strip_prefix("file://").unwrap_or(url);
    let s = percent_decode(s);
    if s.len() > 1 {
        s.trim_end_matches('/').to_string()
    } else {
        s
    }
}

pub fn tidy_spec(spec: &str) -> String {
    let mut out = composed(spec);
    while out.contains("//") {
        out = out.replace("//", "/");
    }
    if out.len() > 1 {
        out.truncate(out.trim_end_matches('/').len());
    }
    out
}

pub fn path_to_url(path: &str) -> String {
    format!("file://{}/", percent_encode(path))
}

fn tile_url(path: &str, sys: &dyn System) -> String {
    if path.ends_with(".app") || sys.is_dir(Path::new(path)) {
        path_to_url(path)
    } else {
        format!("file://{}", percent_encode(path))
    }
}

fn repaired(mut tile: Value, spec: &str, ctx: &Ctx) -> Value {
    let document = tile
        .as_dictionary()
        .and_then(|t| t.get("tile-type"))
        .and_then(Value::as_string)
        == Some("file-tile");
    let path = expand(spec, &ctx.home);
    let want = tile_url(&path, ctx.sys);
    let path = composed(&path);
    if !document || want.ends_with('/') {
        return tile;
    }
    if let Some(url) = tile
        .as_dictionary_mut()
        .and_then(|t| t.get_mut("tile-data"))
        .and_then(Value::as_dictionary_mut)
        .and_then(|t| t.get_mut("file-data"))
        .and_then(Value::as_dictionary_mut)
        .and_then(|f| f.get_mut("_CFURLString"))
    {
        let same = |u: &str| u.ends_with('/') && tidy_spec(&url_to_path(u)) == path;
        if url.as_string().is_some_and(same) {
            *url = Value::String(want);
        }
    }
    tile
}

pub fn contract(path: &str, home: &Path) -> String {
    let path = composed(path);
    let h = composed(&home.to_string_lossy());
    if let Some(rest) = path.strip_prefix(&h) {
        if rest.is_empty() {
            return "~".into();
        }
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    path
}

fn expand(spec: &str, home: &Path) -> String {
    if spec == "~" {
        home.to_string_lossy().into_owned()
    } else if let Some(r) = spec.strip_prefix("~/") {
        crate::ctx::in_home(home, r).to_string_lossy().into_owned()
    } else {
        spec.to_string()
    }
}

pub fn tile_to_spec(tile: &Value, home: &Path) -> String {
    let Some(d) = tile.as_dictionary() else {
        return "other:?".into();
    };
    let tt = d.get("tile-type").and_then(Value::as_string).unwrap_or("");
    match tt {
        "spacer-tile" => "spacer".into(),
        "small-spacer-tile" => "spacer:small".into(),
        "flex-spacer-tile" => "spacer:flex".into(),
        _ => {
            let url = d
                .get("tile-data")
                .and_then(Value::as_dictionary)
                .and_then(|td| td.get("file-data"))
                .and_then(Value::as_dictionary)
                .and_then(|fd| fd.get("_CFURLString"))
                .and_then(Value::as_string);
            match url {
                Some(u) => contract(&tidy_spec(&url_to_path(u)), home),
                None => format!("other:{tt}"),
            }
        }
    }
}

pub fn parse_tiles(arr: Option<&Value>, home: &Path) -> Vec<String> {
    arr.and_then(Value::as_array)
        .map(|a| a.iter().map(|t| tile_to_spec(t, home)).collect())
        .unwrap_or_default()
}

pub fn build_tile(spec: &str, right: bool, sys: &dyn System, home: &Path) -> Option<Value> {
    let mut tile = Dictionary::new();
    let spacer = match spec {
        "spacer" => Some("spacer-tile"),
        "spacer:small" => Some("small-spacer-tile"),
        "spacer:flex" => Some("flex-spacer-tile"),
        _ => None,
    };
    if let Some(tt) = spacer {
        tile.insert("tile-data".into(), Value::Dictionary(Dictionary::new()));
        tile.insert("tile-type".into(), Value::String(tt.into()));
        return Some(Value::Dictionary(tile));
    }
    if spec.starts_with("other:") {
        return None;
    }
    let path = expand(spec, home);
    let url = tile_url(&path, sys);
    let mut fd = Dictionary::new();
    fd.insert("_CFURLString".into(), Value::String(url));
    fd.insert("_CFURLStringType".into(), Value::Integer(15.into()));
    let mut td = Dictionary::new();
    td.insert("file-data".into(), Value::Dictionary(fd));
    let is_dir = right && !path.ends_with(".app") && sys.is_dir(Path::new(&path));
    tile.insert("tile-data".into(), Value::Dictionary(td));
    tile.insert(
        "tile-type".into(),
        Value::String(
            if is_dir {
                "directory-tile"
            } else {
                "file-tile"
            }
            .into(),
        ),
    );
    Some(Value::Dictionary(tile))
}

pub fn first_difference(r: &[String], m: &[String]) -> String {
    for (i, (a, b)) in r.iter().zip(m.iter()).enumerate() {
        if a != b {
            return format!("; first difference at {}: repo {a}, mac {b}", i + 1);
        }
    }
    if r.len() != m.len() {
        if r.len() > m.len() {
            format!("; repo adds {}", r[m.len()..].join(", "))
        } else {
            format!("; mac has extra {}", m[r.len()..].join(", "))
        }
    } else {
        String::new()
    }
}

fn enriched(d: &Dictionary) -> bool {
    let apps = d.get(DockSide::Left.plist_key()).and_then(Value::as_array);
    match apps {
        Some(a) => a.iter().all(|t| {
            let Some(td) = t.as_dictionary() else {
                return true;
            };
            let is_file = td.get("tile-type").and_then(Value::as_string) == Some("file-tile");
            !is_file
                || td
                    .get("tile-data")
                    .and_then(Value::as_dictionary)
                    .map(|x| x.contains_key("file-label"))
                    .unwrap_or(false)
        }),
        None => true,
    }
}

fn side_label(side: DockSide) -> &'static str {
    match side {
        DockSide::Left => "Dock, left (apps)",
        DockSide::Right => "Dock, right (folders)",
    }
}

fn has_side(t: &dyn TableLike, side: &str) -> bool {
    tomlutil::nested_ref(t, &["dock"])
        .map(|d| d.contains_key(side))
        .unwrap_or(false)
}

pub fn effective_below(
    ctx: &Ctx,
    doc: &DocumentMut,
    layer: &Layer,
    side: &str,
) -> Option<Vec<String>> {
    crate::layers::deciding(&ctx.below(layer), &|l| {
        ctx.table(doc, l)
            .map(|t| has_side(t, side))
            .unwrap_or(false)
    })
    .map(|l| side_list(ctx, doc, &l, side))
}

pub fn layer_side(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, side: &str) -> Vec<String> {
    let declared = |l: &Layer| {
        ctx.table(doc, l)
            .map(|t| has_side(t, side))
            .unwrap_or(false)
    };
    if declared(layer) {
        return side_list(ctx, doc, layer, side);
    }
    match layer {
        Layer::Machine(m) => ctx
            .config
            .desired_for(m)
            .ok()
            .and_then(|d| d.dock)
            .and_then(|d| if side == "right" { d.right } else { d.left })
            .map(|l| l.iter().map(|s| composed(s)).collect())
            .unwrap_or_default(),
        Layer::Profile(_) if declared(&Layer::Shared) => side_list(ctx, doc, &Layer::Shared, side),
        _ if declared(&Layer::Base) => side_list(ctx, doc, &Layer::Base, side),
        _ => Vec::new(),
    }
}

fn side_list(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, side: &str) -> Vec<String> {
    ctx.table(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
        .and_then(|d| d.get(side))
        .and_then(Item::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(composed)).collect())
        .unwrap_or_default()
}

fn occurrences(list: &[String], spec: &str) -> usize {
    list.iter().filter(|s| *s == spec).count()
}

pub fn keep_missing(
    old: &[String],
    list: &mut Vec<String>,
    is_missing: &dyn Fn(&str, usize) -> bool,
) -> Vec<String> {
    let mut kept = Vec::new();
    for (i, s) in old.iter().enumerate() {
        let nth = occurrences(&old[..=i], s);
        let there = if s.starts_with("other:") {
            occurrences(list, s) >= nth
        } else {
            list.contains(s)
        };
        if there || !is_missing(s, nth) {
            continue;
        }
        let anchor = old[..i]
            .iter()
            .rev()
            .filter(|p| !p.starts_with("spacer"))
            .find_map(|p| list.iter().position(|x| x == p));
        list.insert(anchor.map(|a| a + 1).unwrap_or(0), s.clone());
        kept.push(s.clone());
    }
    kept
}

fn rebuild_sides(dict: &mut Dictionary, sel: &[(&Entry, DockSide)], ctx: &Ctx) {
    for (e, side) in sel {
        let Some(Val::List(specs)) = &e.repo else {
            continue;
        };
        let right = *side == DockSide::Right;
        let mut kept: Vec<Value> = dict
            .get(side.plist_key())
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter(|t| tile_to_spec(t, &ctx.home).starts_with("other:"))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut current: Vec<Value> = dict
            .get(side.plist_key())
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let tiles: Vec<Value> = specs
            .iter()
            .filter_map(|s| {
                if s.starts_with("other:") {
                    let pos = kept.iter().position(|t| tile_to_spec(t, &ctx.home) == *s)?;
                    return Some(kept.remove(pos));
                }
                if !s.starts_with("spacer") {
                    if let Some(pos) = current
                        .iter()
                        .position(|t| tile_to_spec(t, &ctx.home) == *s)
                    {
                        return Some(repaired(current.remove(pos), s, ctx));
                    }
                }
                build_tile(s, right, ctx.sys, &ctx.home)
            })
            .collect();
        dict.insert(side.plist_key().into(), Value::Array(tiles));
    }
}

impl Area for Dock {
    fn kind(&self) -> AreaKind {
        AreaKind::Dock
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        let Some(dock) = &ctx.desired.dock else {
            return Ok(self.undeclared(ctx));
        };
        let read = try_read_domain(ctx.sys, DOMAIN, false);
        let dict = read.clone().unwrap_or_default();
        let sides: Vec<(DockSide, &Vec<String>)> = [
            (DockSide::Left, dock.left.as_ref()),
            (DockSide::Right, dock.right.as_ref()),
        ]
        .into_iter()
        .filter_map(|(side, specs)| specs.map(|s| (side, s)))
        .collect();
        let state = crate::state::State::load(ctx.sys, &ctx.state_path).ok();
        let mut out = Vec::new();
        for (side, specs) in sides {
            let mac = parse_tiles(dict.get(side.plist_key()), &ctx.home);
            let last: Vec<String> = state
                .as_ref()
                .and_then(|s| s.get(&EntryId::Dock(side).key()))
                .and_then(|v| v.strip_prefix("list:"))
                .map(|v| v.split('\u{1f}').map(String::from).collect())
                .unwrap_or_default();
            let (repo, missing) = present_specs(ctx, specs, &mac, &last);
            let note = if missing.is_empty() {
                None
            } else {
                Some(format!("{SKIPPED}{}", missing.join(", ")))
            };
            let mut entry = dock_entry(side, Some(Val::List(repo)), mac, note);
            if read.is_none() {
                entry.unreadable = Some(Unreadable::Domain);
                entry.note = Some(UNREADABLE.to_string());
            }
            out.push(entry);
        }
        Ok(out)
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        let declared = |side: DockSide| {
            ctx.desired.dock.as_ref().is_some_and(|d| match side {
                DockSide::Left => d.left.is_some(),
                DockSide::Right => d.right.is_some(),
            })
        };
        unmanaged_dock(ctx)
            .into_iter()
            .filter(|e| !matches!(e.id, EntryId::Dock(side) if declared(side)))
            .collect()
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        match (&e.repo, &e.mac) {
            (Some(Val::List(r)), Some(Val::List(m))) => format!(
                "rebuild {} ({} to {} entries{}), then restart the Dock",
                e.label,
                m.len(),
                r.len(),
                first_difference(r, m)
            ),
            _ => "rebuild the Dock".into(),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        let sel: Vec<(&Entry, DockSide)> = sel
            .iter()
            .filter_map(|e| match e.id {
                EntryId::Dock(side) => Some((*e, side)),
                _ => None,
            })
            .collect();
        if sel.is_empty() {
            return Ok(done);
        }
        let mut dict = read_domain(ctx.sys, DOMAIN, false);
        if dict.is_empty() {
            bail!("cannot read com.apple.dock");
        }
        let before: Vec<Vec<String>> = sel
            .iter()
            .map(|(_, side)| parse_tiles(dict.get(side.plist_key()), &ctx.home))
            .collect();
        let (wanted, unmade) = wanted_lists(&sel, &before);
        if !unmade.is_empty() {
            done.notes.push(format!(
                "heimr cannot recreate {} in the Dock; add {} by hand, or capture the removal",
                unmade.join(", "),
                if unmade.len() == 1 { "it" } else { "them" }
            ));
            if wanted == before {
                return Ok(done);
            }
        }
        rebuild_sides(&mut dict, &sel, ctx);
        let mut settled = false;
        for attempt in 0..2 {
            let mut d = if attempt == 0 {
                dict.clone()
            } else {
                read_domain(ctx.sys, DOMAIN, false)
            };
            if d.is_empty() {
                bail!("cannot read com.apple.dock after the first try, so heimr left the Dock in its current state");
            }
            if attempt > 0 {
                rebuild_sides(&mut d, &sel, ctx);
            }
            import_dock(ctx, d)?;
            if dock_settled(ctx, &sel, &wanted) {
                settled = true;
                break;
            }
        }
        count_kept(ctx, (&sel, &wanted), settled, &mut done);
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::Dock(side) = e.id else {
            return None;
        };
        Some(areas::place(ctx, doc, to, &|t| has_side(t, side.name())))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let (EntryId::Dock(side), Some(Val::List(mac))) = (&e.id, &e.mac) else {
                continue;
            };
            let side = side.name();
            let layer = areas::place(ctx, doc, to, &|t| has_side(t, side));
            let mut list = mac.clone();
            let declared =
                tomlutil::layer_table_ref(doc, &layer).is_some_and(|t| has_side(t, side));
            let old = if declared {
                side_list(ctx, doc, &layer, side)
            } else {
                effective_below(ctx, doc, &layer, side).unwrap_or_default()
            };
            if matches!(layer, Layer::Machine(_)) {
                done.notes
                    .extend(dropped_notes(ctx, e, (&layer, side), &old, &list));
            } else {
                done.notes
                    .extend(keep_in_layer(ctx, e, &layer, &old, &mut list));
            }
            let lt = tomlutil::layer_table_mut(doc, &layer, true)
                .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
            let dt = tomlutil::nested_mut(lt, &["dock"], true)
                .ok_or_else(|| anyhow!("[dock] is not a table"))?;
            tomlutil::set_string_array(dt, side, &list);
            let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
                tomlutil::remove_key(t, &["dock"], side)
            });
            let others = areas::elsewhere(ctx, doc, &|t| has_side(t, side));
            done.notes.extend(areas::layering_notes(
                ctx, &e.label, &layer, &cleared, &others,
            ));
            done.keys.push(e.key());
        }
        Ok(done)
    }
}

pub fn earlier_tiles(ctx: &Ctx, old: Option<&Value>) -> (Vec<Value>, Vec<String>) {
    let mut tiles = Vec::new();
    let mut gone = Vec::new();
    for tile in old.and_then(Value::as_array).into_iter().flatten() {
        let spec = tile_to_spec(tile, &ctx.home);
        if spec.starts_with("other:") || !not_here(ctx, &spec) {
            tiles.push(tile.clone());
        } else {
            gone.push(spec);
        }
    }
    (tiles, gone)
}

fn as_shown_now(ctx: &Ctx, tiles: Vec<Value>, now: Option<&Value>) -> Vec<Value> {
    let mut now = now.and_then(Value::as_array).cloned().unwrap_or_default();
    tiles
        .into_iter()
        .map(|tile| {
            let spec = tile_to_spec(&tile, &ctx.home);
            let here = now.iter().position(|t| tile_to_spec(t, &ctx.home) == spec);
            here.map_or(tile, |at| now.remove(at))
        })
        .collect()
}

pub fn put_back(ctx: &Ctx, sel: &[&PutBack]) -> Result<Done> {
    let mut done = Done::default();
    let mut dict = read_domain(ctx.sys, DOMAIN, false);
    if dict.is_empty() {
        bail!("cannot read com.apple.dock");
    }
    let mut sides = Vec::new();
    let mut wanted = Vec::new();
    for p in sel {
        let EntryId::Dock(side) = p.entry.id else {
            continue;
        };
        let (tiles, gone) = earlier_tiles(ctx, p.old.as_ref());
        if !gone.is_empty() {
            done.notes.push(format!(
                "{}: no longer on this Mac, so left out: {}",
                p.entry.label,
                gone.join(", ")
            ));
        }
        let now = dict.get(side.plist_key());
        let tiles = Value::Array(as_shown_now(ctx, tiles, now));
        wanted.push(parse_tiles(Some(&tiles), &ctx.home));
        dict.insert(side.plist_key().into(), tiles);
        sides.push((&p.entry, side));
    }
    import_dock(ctx, dict)?;
    let settled = dock_settled(ctx, &sides, &wanted);
    count_kept(ctx, (&sides, &wanted), settled, &mut done);
    Ok(done)
}

fn not_here(ctx: &Ctx, spec: &str) -> bool {
    !spec.starts_with("spacer") && !ctx.sys.exists(Path::new(&expand(spec, &ctx.home)))
}

fn keep_in_layer(
    ctx: &Ctx,
    e: &Entry,
    layer: &Layer,
    old: &[String],
    list: &mut Vec<String>,
) -> Option<String> {
    let wanted: &[String] = match &e.repo {
        Some(Val::List(l)) => l,
        _ => &[],
    };
    let old: Vec<String> = old
        .iter()
        .map(|s| contract(&tidy_spec(s), &ctx.home))
        .collect();
    let kept = keep_missing(&old, list, &|s, nth| {
        if s.starts_with("other:") {
            nth > occurrences(wanted, s)
        } else {
            not_here(ctx, s)
        }
    });
    (!kept.is_empty()).then(|| {
        format!(
            "{}: kept {} in {} because this Mac does not have them",
            e.label,
            kept.join(", "),
            layer.label()
        )
    })
}

fn dropped_notes(
    ctx: &Ctx,
    e: &Entry,
    (layer, side): (&Layer, &str),
    old: &[String],
    list: &[String],
) -> Vec<String> {
    let right = if side == "right" { " --right" } else { "" };
    old.iter()
        .map(|s| contract(&tidy_spec(s), &ctx.home))
        .filter(|s| !s.starts_with("other:") && !list.contains(s) && not_here(ctx, s))
        .map(|s| {
            format!(
                "{}: {s} is not on this Mac and is no longer in {}; `heimr dock add {}{right} --to here` adds it again",
                e.label,
                layer.label(),
                shell_quote(&s)
            )
        })
        .collect()
}

fn dock_entry(side: DockSide, repo: Option<Val>, mac: Vec<String>, note: Option<String>) -> Entry {
    Entry {
        id: EntryId::Dock(side),
        label: side_label(side).into(),
        display: None,
        repo,
        mac: Some(Val::List(mac)),
        needs_root: false,
        note,
        unreadable: None,
        versions: None,
    }
}

fn unmanaged_dock(ctx: &Ctx) -> Vec<Entry> {
    let Some(dict) = try_read_domain(ctx.sys, DOMAIN, false) else {
        return Vec::new();
    };
    [DockSide::Left, DockSide::Right]
        .into_iter()
        .map(|side| {
            dock_entry(
                side,
                None,
                parse_tiles(dict.get(side.plist_key()), &ctx.home),
                None,
            )
        })
        .collect()
}

fn present_specs(
    ctx: &Ctx,
    specs: &[String],
    mac: &[String],
    last: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut repo = Vec::new();
    let mut missing = Vec::new();
    for s in specs {
        let s = &contract(&tidy_spec(s), &ctx.home);
        if s.starts_with("spacer") {
            repo.push(s.clone());
            continue;
        }
        if s.starts_with("other:") {
            let here = occurrences(mac, s).max(occurrences(last, s));
            if occurrences(&repo, s) < here {
                repo.push(s.clone());
            } else {
                missing.push(s.clone());
            }
            continue;
        }
        let p = expand(s, &ctx.home);
        if ctx.sys.exists(Path::new(&p)) || mac.contains(s) {
            repo.push(s.clone());
        } else {
            missing.push(s.clone());
        }
    }
    (repo, missing)
}

fn wanted_lists(
    sel: &[(&Entry, DockSide)],
    before: &[Vec<String>],
) -> (Vec<Vec<String>>, Vec<String>) {
    let mut unmade: Vec<String> = Vec::new();
    let wanted = sel
        .iter()
        .zip(before)
        .map(|((e, _), mac)| {
            let mut made: Vec<String> = Vec::new();
            if let Some(Val::List(l)) = &e.repo {
                for s in l {
                    if s.starts_with("other:") && occurrences(&made, s) >= occurrences(mac, s) {
                        unmade.push(s.clone());
                    } else {
                        made.push(s.clone());
                    }
                }
            }
            made
        })
        .collect();
    (wanted, unmade)
}

fn import_dock(ctx: &Ctx, d: Dictionary) -> Result<()> {
    let xml = plistutil::to_xml(&Value::Dictionary(d))?;
    let file = ctx.sys.temp_file("dock.plist", &xml, 0o600)?;
    let path = file
        .to_str()
        .ok_or_else(|| anyhow!("temp path is not UTF-8"))?;
    let out = ctx.sys.run("defaults", &["import", DOMAIN, path]);
    let _ = ctx.sys.remove(&file);
    let out = out?;
    if !out.ok() {
        bail!(
            "defaults import com.apple.dock failed: {}",
            out.stderr.trim()
        );
    }
    let _ = ctx.sys.run("killall", &["Dock"]);
    Ok(())
}

fn lists_now(ctx: &Ctx, sel: &[(&Entry, DockSide)]) -> Vec<Vec<String>> {
    let now = read_domain(ctx.sys, DOMAIN, false);
    sel.iter()
        .map(|(_, side)| parse_tiles(now.get(side.plist_key()), &ctx.home))
        .collect()
}

fn count_kept(
    ctx: &Ctx,
    (sides, wanted): (&[(&Entry, DockSide)], &[Vec<String>]),
    settled: bool,
    done: &mut Done,
) {
    let now = lists_now(ctx, sides);
    if !settled {
        done.notes.push(NOT_SETTLED.into());
    }
    let kept = (0..sides.len()).filter(|at| settled || now[*at] == wanted[*at]);
    done.keys.extend(kept.map(|at| sides[at].0.key()));
}

fn dock_settled(ctx: &Ctx, sel: &[(&Entry, DockSide)], wanted: &[Vec<String>]) -> bool {
    let mut stable = 0;
    for _ in 0..40 {
        ctx.sys.pause(500);
        let now = read_domain(ctx.sys, DOMAIN, false);
        let lists: Vec<Vec<String>> = sel
            .iter()
            .map(|(_, side)| parse_tiles(now.get(side.plist_key()), &ctx.home))
            .collect();
        if lists != wanted {
            stable = 0;
            continue;
        }
        if enriched(&now) {
            stable += 1;
            if stable >= 2 {
                return true;
            }
        }
    }
    false
}
