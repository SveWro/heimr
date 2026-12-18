use crate::areas::defaults::{read_domain, try_read_domain, UNREADABLE};
use crate::areas::{self, Area, AreaKind, Done};
use crate::ctx::Ctx;
use crate::model::{DockSide, Entry, EntryId, Unreadable, Val};
use crate::plistutil;
use crate::system::System;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, bail, Result};
use plist::{Dictionary, Value};
use std::path::Path;
use toml_edit::{DocumentMut, Item, TableLike};

pub struct Dock;
pub const DOMAIN: &str = "com.apple.dock";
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
    if spec.len() > 1 {
        spec.trim_end_matches('/').to_string()
    } else {
        spec.to_string()
    }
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
    let want = tile_url(&expand(spec, &ctx.home), ctx.sys);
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
        if url.as_string().is_some_and(|u| u == format!("{want}/")) {
            *url = Value::String(want);
        }
    }
    tile
}

pub fn contract(path: &str, home: &Path) -> String {
    let h = home.to_string_lossy();
    if let Some(rest) = path.strip_prefix(h.as_ref()) {
        if rest.is_empty() {
            return "~".into();
        }
        if rest.starts_with('/') {
            return format!("~{rest}");
        }
    }
    path.to_string()
}

fn expand(spec: &str, home: &Path) -> String {
    if spec == "~" {
        home.to_string_lossy().into_owned()
    } else if let Some(r) = spec.strip_prefix("~/") {
        home.join(r).to_string_lossy().into_owned()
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
                Some(u) => contract(&url_to_path(u), home),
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
        tomlutil::layer_table_ref(doc, l)
            .map(|t| has_side(t, side))
            .unwrap_or(false)
    })
    .map(|l| side_list(doc, &l, side))
}

pub fn layer_side(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, side: &str) -> Vec<String> {
    let declared = |l: &Layer| {
        tomlutil::layer_table_ref(doc, l)
            .map(|t| has_side(t, side))
            .unwrap_or(false)
    };
    if declared(layer) {
        return side_list(doc, layer, side);
    }
    match layer {
        Layer::Machine(m) => ctx
            .config
            .desired_for(m)
            .ok()
            .and_then(|d| d.dock)
            .and_then(|d| if side == "right" { d.right } else { d.left })
            .unwrap_or_default(),
        Layer::Profile(_) if declared(&Layer::Shared) => side_list(doc, &Layer::Shared, side),
        _ => Vec::new(),
    }
}

fn side_list(doc: &DocumentMut, layer: &Layer, side: &str) -> Vec<String> {
    tomlutil::layer_table_ref(doc, layer)
        .and_then(|t| tomlutil::nested_ref(t, &["dock"]))
        .and_then(|d| d.get(side))
        .and_then(Item::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

pub fn keep_missing(
    old: &[String],
    list: &mut Vec<String>,
    is_missing: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut kept = Vec::new();
    for (i, s) in old.iter().enumerate() {
        if list.contains(s) || !is_missing(s) {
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
                bail!("cannot read com.apple.dock after the first try, so heimr left the Dock as it is now");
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
        if !settled {
            done.notes.push(
                "the Dock has not settled on the new list; check `heimr status dock` in a moment"
                    .into(),
            );
        }
        done.keys.extend(sel.iter().map(|(e, _)| e.key()));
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
            if !matches!(layer, Layer::Machine(_)) {
                let old = side_list(doc, &layer, side);
                let wanted: Vec<String> = match &e.repo {
                    Some(Val::List(l)) => l.clone(),
                    _ => Vec::new(),
                };
                let kept = keep_missing(&old, &mut list, &|s| {
                    !s.starts_with("spacer")
                        && if s.starts_with("other:") {
                            !wanted.iter().any(|w| w == s)
                        } else {
                            !ctx.sys.exists(Path::new(&expand(s, &ctx.home)))
                        }
                });
                if !kept.is_empty() {
                    done.notes.push(format!(
                        "{}: kept {} in {} because this Mac does not have them",
                        e.label,
                        kept.join(", "),
                        layer.label()
                    ));
                }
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
            if mac.contains(s) || last.contains(s) {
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
        .map(|((e, _), mac)| match &e.repo {
            Some(Val::List(l)) => l
                .iter()
                .filter(|s| {
                    let lacking = s.starts_with("other:") && !mac.contains(s);
                    if lacking {
                        unmade.push((*s).clone());
                    }
                    !lacking
                })
                .cloned()
                .collect(),
            _ => vec![],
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

fn dock_settled(ctx: &Ctx, sel: &[(&Entry, DockSide)], wanted: &[Vec<String>]) -> bool {
    let mut stable = 0;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(500));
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
