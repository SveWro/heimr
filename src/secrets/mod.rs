pub mod commands;
pub mod compare;
mod filler;
mod fresh;
pub mod leftover;
mod lookup;
pub mod question;
mod random;
pub mod reader;
pub mod seen;
pub mod template;
pub mod upkeep;
pub mod veil;

use crate::areas::files::{self, key_or_token_in_value, sha256};
use crate::areas::packages::percent_decoded;
use crate::commands::NOT_A_SECRET;
use crate::copies;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::links;
use crate::model::OTHER_TEXT;
use crate::tomlutil::Layer;
use fresh::{lines_to_ask_about, Texts};
use plist::Value;
use question::Text;
use seen::Seen;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use template::{
    without_end, Flaw, Held, Reference, Template, LARGEST_COPY, LINE_ENDS, SHORTEST_VALUE,
};

pub const PRIVATE: u32 = 0o600;
const NO_PERSON: &str =
    "holds values of references, and heimr reads them only for a user at a terminal";
pub const IN_THE_TRASH: &str = "the file holds the values of its references and remains in the Trash until the Trash is emptied";
pub const ALLOW_TEXT: &str = "--allow-text";

pub fn listed(ctx: &Ctx, rel: &str) -> bool {
    ctx.desired.files_secrets.iter().any(|f| f == rel)
}

pub fn holds(ctx: &Ctx, rel: &str) -> bool {
    listed(ctx, rel) || holds_values(ctx, rel)
}

pub fn holds_values(ctx: &Ctx, rel: &str) -> bool {
    let seen = Seen::open(ctx);
    if seen.knows(rel) {
        return true;
    }
    let mac = ctx.sys.read(&ctx.home.join(rel)).ok().flatten();
    mac.is_some_and(|mac| {
        let copy = deciding_copy(ctx, rel);
        if seen.trouble().is_some() {
            return copy.as_ref() != Some(&mac);
        }
        let sides = (copy.as_deref(), mac.as_slice());
        filled_in(&seen, rel, sides) || !elsewhere(&seen, rel, sides).is_empty()
    })
}

pub fn waits_for_a_person(ctx: &Ctx, rel: &str) -> bool {
    let seen = Seen::open(ctx);
    let own = || {
        let mac = ctx.sys.read(&ctx.home.join(rel)).ok().flatten();
        let copy = deciding_copy(ctx, rel);
        mac.is_some_and(|mac| filled_in(&seen, rel, (copy.as_deref(), &mac)))
    };
    listed(ctx, rel) || own()
}

pub fn trouble(ctx: &Ctx) -> Option<String> {
    Seen::open(ctx).trouble()
}

fn elsewhere(seen: &Seen, rel: &str, (copy, mac): (Option<&[u8]>, &[u8])) -> Vec<String> {
    let (copy, mac) = (
        String::from_utf8_lossy(copy.unwrap_or_default()),
        String::from_utf8_lossy(mac),
    );
    seen.found(Some(rel), &lines_beyond(&copy, &mac), &[])
}

pub fn lines_beyond<'t>(copy: &str, text: &'t str) -> Vec<&'t str> {
    let known: HashSet<&str> = copy.split(LINE_ENDS).collect();
    let lines = text.split_inclusive(LINE_ENDS).map(without_end);
    lines.filter(|line| !known.contains(line)).collect()
}

fn texts<'v>(value: &'v Value, out: &mut Vec<Cow<'v, str>>) {
    match value {
        Value::String(text) => out.push(text.into()),
        Value::Data(bytes) => out.push(String::from_utf8_lossy(bytes)),
        Value::Integer(number) => out.push(number.to_string().into()),
        Value::Array(list) => list.iter().for_each(|v| texts(v, out)),
        Value::Dictionary(dict) => {
            for (key, v) in dict {
                out.push(key.into());
                texts(v, out);
            }
        }
        _ => {}
    }
}

fn new_texts<'v>(value: &'v Value, known: Option<&Value>) -> Vec<Cow<'v, str>> {
    let (mut now, mut before) = (Vec::new(), Vec::new());
    texts(value, &mut now);
    known.into_iter().for_each(|v| texts(v, &mut before));
    now.retain(|text| !before.contains(text));
    now
}

pub fn in_setting(ctx: &Ctx, value: &Value, known: Option<&Value>) -> Vec<String> {
    let seen = Seen::open(ctx);
    if seen.is_empty() {
        return Vec::new();
    }
    let new = new_texts(value, known);
    let new: Vec<&str> = new.iter().map(|text| text.as_ref()).collect();
    seen.found(None, &new, &[])
}

pub fn cannot_tell(ctx: &Ctx, value: &Value, known: Option<&Value>) -> bool {
    let new = new_texts(value, known);
    new.iter().any(|text| text.len() >= SHORTEST_VALUE) && trouble(ctx).is_some()
}

pub fn left_here(ctx: &Ctx, value: &Value, known: Option<&Value>) -> Option<String> {
    let names = in_setting(ctx, value, known);
    if !names.is_empty() {
        return Some(stays_here(&names));
    }
    token_in_setting(value, known).or_else(|| {
        cannot_tell(ctx, value, known).then(|| "may hold a secret, and heimr cannot check this at the moment, so it remains on this Mac; `heimr check` shows the reason".into())
    })
}

fn token_in_setting(value: &Value, known: Option<&Value>) -> Option<String> {
    let new = known.and_then(key_or_token_in_value).is_none();
    let what = key_or_token_in_value(value).filter(|_| new)?;
    Some(format!(
        "{what}, so it remains on this Mac; if it is no secret, write it into {CONFIG_FILE} by hand and end the line with {NOT_A_SECRET}"
    ))
}

fn stays_here(names: &[String]) -> String {
    format!(
        "holds a value heimr knows for {}, and heimr puts references only into files, so it remains on this Mac; {}",
        crate::agent::listing(names),
        if_no_secret(names)
    )
}

pub fn if_no_secret(names: &[String]) -> String {
    format!(
        "if it is no secret, add {} to files.not_secret in {CONFIG_FILE}, and heimr stops looking for its values",
        crate::agent::listing(names)
    )
}

pub fn warn_before_writing(ctx: &Ctx, value: &Value) {
    let names = in_setting(ctx, value, None);
    let kept = format!("{CONFIG_FILE} keeps it in plain text for every Mac");
    let why = match key_or_token_in_value(value) {
        _ if !names.is_empty() => format!(
            "the value holds one heimr knows for {}, and {kept}; {}",
            crate::agent::listing(&names),
            if_no_secret(&names)
        ),
        Some(what) => format!("the value {what}, and {kept}"),
        None if cannot_tell(ctx, value, None) => {
            format!("heimr cannot determine at present whether the value is a secret, and {kept}; `heimr check` shows the reason")
        }
        None => return,
    };
    crate::ui::warn(&why);
}

pub fn texts_left_here(ctx: &Ctx, texts: &[&str]) -> Option<String> {
    let decoded = texts.iter().map(|text| percent_decoded(text));
    let all = texts.iter().map(|text| text.to_string()).chain(decoded);
    left_here(ctx, &Value::Array(all.map(Value::String).collect()), None)
}

fn as_options<'r>(references: impl Iterator<Item = &'r str>) -> String {
    let quoted = references.map(crate::output::shell_quote);
    quoted.map(|name| format!(" --secret {name}")).collect()
}

fn taken(rel: &str, names: &[String], given: &[&Reference]) -> String {
    let given = given.iter().map(|r| r.text());
    let options = as_options(given.chain(names.iter().map(String::as_str)));
    format!(
        "holds a value heimr knows for {}; remove it from the file, or `heimr files add {}{options}` puts the reference there if the value is still the current one; {}",
        crate::agent::listing(names),
        home_name(rel),
        if_no_secret(names)
    )
}

fn deciding_copy(ctx: &Ctx, rel: &str) -> Option<Vec<u8>> {
    copies::deciding(ctx, rel)
        .filter(|c| c.link.is_none())
        .and_then(|c| ctx.sys.read(&c.path).ok()?)
}

fn filled_in(seen: &Seen, rel: &str, (copy, mac): (Option<&[u8]>, &[u8])) -> bool {
    let text = String::from_utf8_lossy(mac);
    let replaced = |copy| {
        let named = template::placeholders(copy);
        named.iter().any(|p| !text.contains(p.as_str()))
    };
    seen.knows(rel) || copy.is_some_and(replaced) || seen.left_in(rel, &[&text], &[]).is_some()
}

pub enum Side {
    Plain,
    Compared(String),
    Flawed(Flaw),
}

pub fn mac_side(ctx: &Ctx, seen: &mut Seen, rel: &str, (copy, mac): (&[u8], &[u8])) -> Side {
    if !listed(ctx, rel) {
        if copy == mac {
            seen.forget(rel);
            return Side::Plain;
        }
        let sides = (Some(copy), mac);
        if !filled_in(seen, rel, sides) && elsewhere(seen, rel, sides).is_empty() {
            return Side::Plain;
        }
        let known = seen.copy_of(rel, mac);
        return Side::Compared(known.unwrap_or_else(|| other_text(seen, mac)));
    }
    let template = match Template::of(copy) {
        Ok(template) => template,
        Err(flaw) => return Side::Flawed(flaw),
    };
    let own = sha256(copy);
    if copy == mac {
        return Side::Compared(if template.has_references() {
            other_text(seen, mac)
        } else {
            own
        });
    }
    let places = template.values(mac);
    let edited = places.as_ref().is_some_and(|p| seen.edited(rel, mac, p));
    if let Some(known) = seen.copy_of(rel, mac).filter(|_| !edited) {
        return Side::Compared(known);
    }
    match places {
        Some(places) if !edited => {
            seen.noticed(rel, (&own, mac), &places);
            Side::Compared(own)
        }
        _ => Side::Compared(other_text(seen, mac)),
    }
}

fn other_text(seen: &mut Seen, mac: &[u8]) -> String {
    let seal = seen.seal(mac).unwrap_or_else(|| "unknown".into());
    format!("{OTHER_TEXT}{seal}")
}

pub fn private_mode(declared: Option<u32>) -> u32 {
    declared.map_or(PRIVATE, |m| m & 0o700)
}

pub fn person(ctx: &Ctx) -> bool {
    ctx.interactive && ctx.sys.person(true)
}

pub fn plan_text(ctx: &Ctx, rel: &str) -> String {
    if !listed(ctx, rel) {
        return String::new();
    }
    let names: Vec<String> = deciding_copy(ctx, rel)
        .and_then(|bytes| Template::of(&bytes).ok())
        .map(|t| t.references().iter().map(Reference::to_string).collect())
        .unwrap_or_default();
    if names.is_empty() {
        return String::new();
    }
    format!(", with {}", crate::agent::listing(&names))
}

pub fn mac_note(ctx: &Ctx, rel: &str, copy: &[u8], mac: Option<&[u8]>) -> Option<String> {
    let mac = mac.filter(|_| listed(ctx, rel))?;
    if mac == copy && Template::of(copy).is_ok_and(|t| t.has_references()) {
        return Some(
            "the file holds the references themselves, `heimr files refresh` fills in the values"
                .into(),
        );
    }
    let mode = ctx.sys.mode_of(&ctx.home.join(rel))? & 0o777;
    (mode & 0o077 != 0 && !ctx.desired.files_mode.contains_key(rel))
        .then(|| format!("mode {mode:o} lets others read it, `heimr files refresh` sets 600"))
}

pub fn take_back(rel: &str) -> String {
    format!(
        "has text heimr filled in for references, and files.secrets does not list it any more; list it there again, or remove every secret from it and run `heimr files add {} --plain`",
        home_name(rel)
    )
}

pub fn refuse_unlisted(ctx: &Ctx, rel: &str, data: &[u8]) -> Result<(), String> {
    let seen = Seen::open(ctx);
    if listed(ctx, rel) {
        return seen.damage().map_or(Ok(()), Err);
    }
    if let Some(why) = seen.trouble() {
        return Err(why);
    }
    let copy = deciding_copy(ctx, rel);
    let sides = (copy.as_deref(), data);
    if filled_in(&seen, rel, sides) {
        return Err(take_back(rel));
    }
    refuse_values_of_others(ctx, rel, data)
}

pub fn refuse_values_of_others(ctx: &Ctx, rel: &str, data: &[u8]) -> Result<(), String> {
    let copy = deciding_copy(ctx, rel);
    match elsewhere(&Seen::open(ctx), rel, (copy.as_deref(), data)) {
        names if names.is_empty() => Ok(()),
        names => Err(taken(rel, &names, &[])),
    }
}

pub fn captured(ctx: &Ctx, rel: &str, data: &[u8], to: Option<&Layer>) -> Result<Stored, String> {
    refuse_unlisted(ctx, rel, data)?;
    if !listed(ctx, rel) {
        return Err(take_back(rel));
    }
    if let Some(layer) = to.filter(|l| !listing_reaches(ctx, l, rel)) {
        return Err(format!(
            "{} does not list the file under files.secrets, so its Macs would receive the references as plain text; list it there first",
            layer.label()
        ));
    }
    let copy = deciding_copy(ctx, rel).ok_or("the copy in the repository is missing")?;
    stored(ctx, rel, data, Some(&copy), Wish { added: &[], to })
}

pub fn listing_reaches(ctx: &Ctx, layer: &Layer, rel: &str) -> bool {
    let mut layers = ctx.below(layer);
    layers.extend([Layer::Shared, layer.clone()]);
    let rel = seen::spelling(rel);
    layers
        .iter()
        .filter_map(|l| ctx.config.raw_layer(l)?.files.as_ref())
        .flat_map(|f| &f.secrets)
        .fold(false, |on, name| match name.strip_prefix('-') {
            Some(off) if seen::spelling(off) == rel => false,
            None if seen::spelling(name) == rel => true,
            _ => on,
        })
}

fn values(ctx: &Ctx, references: Vec<Reference>) -> Result<Vec<Held>, String> {
    let read =
        |reference: Reference| reader::read(ctx, &reference).map(|value| Held { reference, value });
    references.into_iter().map(read).collect()
}

fn text_of<'h>(held: &'h [Held], r: &Reference) -> &'h str {
    let of = held.iter().find(|h| h.reference == *r);
    of.map_or("", |h| h.value.text())
}

fn alone(why: &str, rel: &str) -> String {
    format!(
        "{why} only while a user is at this Mac; `heimr apply files {}` in a terminal writes the file",
        home_name(rel)
    )
}

fn home_name(rel: &str) -> String {
    files::quoted_home(&format!("~/{rel}"))
}

fn real_place(ctx: &Ctx, path: &Path) -> PathBuf {
    let there = path.ancestors().find(|p| ctx.sys.exists(p));
    let Some(there) = there else {
        return path.to_path_buf();
    };
    let rest = path.strip_prefix(there).unwrap_or(Path::new(""));
    ctx.sys.resolve(there).join(rest)
}

pub fn clone_around(ctx: &Ctx, rel: &str) -> Option<PathBuf> {
    let target = ctx.home.join(rel);
    let place = target.parent().map_or(target.clone(), |folder| {
        real_place(ctx, folder).join(target.file_name().unwrap_or_default())
    });
    let listed = crate::projects::listed(ctx.sys).unwrap_or_default();
    std::iter::once(ctx.repo.clone())
        .chain(listed.into_values())
        .find(|repo| target.starts_with(repo) || place.starts_with(ctx.sys.resolve(repo)))
}

fn fit_for_values(ctx: &Ctx, rel: &str) -> Result<(), String> {
    if let Some(repo) = clone_around(ctx, rel) {
        return Err(format!(
            "lies inside the repository {}, and heimr writes no secret there",
            crate::ui::tilde(&ctx.home, &repo)
        ));
    }
    let names = ctx.sys.link_count(&ctx.home.join(rel));
    if names > 1 && links::over(ctx, rel).is_none() {
        return Err(format!(
            "is a hard link, and the same file has {names} names, so the secret would show up under each of them; replace it with a copy first"
        ));
    }
    Ok(())
}

pub fn write(ctx: &Ctx, rel: &str, copy: &[u8], runs: bool) -> Result<bool, String> {
    let template = Template::of(copy).map_err(|flaw| flaw.at("the copy in the repository"))?;
    if template.has_references() {
        if !person(ctx) {
            return Err(alone("heimr reads its references", rel));
        }
        fit_for_values(ctx, rel)?;
    }
    let target = ctx.home.join(rel);
    let on_mac = || ctx.sys.read(&target).map_err(|e| format!("{e:#}"));
    let before = on_mac()?;
    let held = values(ctx, template.references())?;
    let text = template.filled(|r| text_of(&held, r));
    let shut = matches!(links::way(ctx, rel), links::Way::Shut(_));
    if shut || on_mac()? != before {
        return Err("changed on this Mac while heimr read its references, nothing written".into());
    }
    let declared = ctx.desired.files_mode.get(rel);
    let mode = private_mode(declared.and_then(|m| files::parse_mode(m)))
        | if declared.is_none() && runs { 0o100 } else { 0 };
    let had = ctx.sys.mode_of(&target).map(|m| m & 0o7777);
    let linked = links::over(ctx, rel).is_some();
    let same = !linked && before.as_deref() == Some(text.as_bytes()) && had == Some(mode);
    if !same {
        put(ctx, rel, (text.as_bytes(), mode), &held)?;
    }
    let mut seen = Seen::open(ctx);
    if held.is_empty() {
        seen.forget(rel);
    } else {
        seen.wrote(rel, (&sha256(copy), text.as_bytes()), &held);
    }
    Ok(!same)
}

fn put(ctx: &Ctx, rel: &str, (text, mode): (&[u8], u32), held: &[Held]) -> Result<(), String> {
    let target = ctx.home.join(rel);
    let before = ctx.sys.read(&target).ok();
    let mut seen = Seen::open(ctx);
    let earlier = match held {
        [] => None,
        _ => Some(seen.expect(rel, held).ok_or_else(|| {
            let place = crate::ui::tilde(&ctx.home, &seen::path(ctx));
            let why = || format!("heimr cannot note in {place} that the file holds secrets");
            format!("{}; nothing written", trouble(ctx).unwrap_or_else(why))
        })?),
    };
    links::write(ctx, rel, text, Some(mode)).map_err(|e| {
        if let Some(earlier) = earlier.filter(|_| ctx.sys.read(&target).ok() == before) {
            seen.restore(rel, earlier);
        }
        format!("{e:#}")
    })
}

pub fn text_beside(ctx: &Ctx, rel: &str, copy: &[u8]) -> Option<String> {
    fit_for_values(ctx, rel).ok()?;
    let mac = ctx.sys.read(&ctx.home.join(rel)).ok().flatten()?;
    if Seen::open(ctx).filled_from(rel, &mac).is_some() {
        return None;
    }
    let template = Template::of(copy).ok()?;
    let held = values(ctx, template.references()).ok()?;
    if template.filled(|r| text_of(&held, r)).as_bytes() == mac {
        return None;
    }
    let places = template.values(&mac)?;
    let edited = places.into_iter().find(|(r, text)| {
        let mut own = held.iter().filter(|h| h.reference == **r);
        own.any(|h| seen::beside(text, h.value.text()))
    });
    edited.map(|(r, _)| r.to_string())
}

pub fn edited_beside(ctx: &Ctx, rel: &str, (copy, mac): (&[u8], &[u8])) -> bool {
    let seen = Seen::open(ctx);
    let template = Template::of(copy).ok();
    let places = template.as_ref().and_then(|t| t.values(mac));
    places.is_some_and(|places| seen.edited(rel, mac, &places))
}

pub struct Stored {
    pub bytes: Vec<u8>,
    pub note: Option<String>,
    held: Option<Vec<Held>>,
}

impl Stored {
    pub fn remember(&self, ctx: &Ctx, rel: &str, data: &[u8]) {
        if question::mode(ctx) == Text::Rehearsed {
            return;
        }
        let copy = sha256(&self.bytes);
        let mut seen = Seen::open(ctx);
        if let Some(held) = &self.held {
            seen.wrote(rel, (&copy, data), held);
            return;
        }
        let template = Template::of(&self.bytes).ok();
        if let Some(places) = template.as_ref().and_then(|t| t.values(data)) {
            seen.noticed(rel, (&copy, data), &places);
        }
    }
}

fn to_option(ctx: &Ctx, to: Option<&Layer>) -> String {
    match to {
        Some(Layer::Machine(m)) if *m == ctx.machine => " --to here".into(),
        Some(l) => format!(" --to {}", crate::output::shell_quote(&l.label())),
        None => String::new(),
    }
}

#[derive(Clone, Copy)]
pub struct Wish<'a> {
    pub added: &'a [Reference],
    pub to: Option<&'a Layer>,
}

impl Wish<'_> {
    fn drops_references(&self) -> bool {
        !self.added.is_empty() || self.to.is_some()
    }

    fn other_way(&self, ctx: &Ctx, rel: &str) -> String {
        format!(
            "{} puts another reference there, or write {} by hand, and then `heimr apply files <file>` takes it over",
            self.command(ctx, rel),
            self.copy(ctx, rel)
        )
    }

    fn after_a_new_value(&self, ctx: &Ctx, rel: &str) -> String {
        format!(
            "the file still has the value from before; put the new value into the file, or make the same change in {} and run `heimr files refresh {}`",
            self.copy(ctx, rel),
            home_name(rel)
        )
    }

    fn command(&self, ctx: &Ctx, rel: &str) -> String {
        let to = to_option(ctx, self.to);
        let given = as_options(self.added.iter().map(Reference::text));
        format!(
            "`heimr files add {}{to}{given} --secret <reference>`",
            home_name(rel)
        )
    }

    fn copy(&self, ctx: &Ctx, rel: &str) -> String {
        let decides = || copies::deciding(ctx, rel).map_or(Layer::Shared, |c| c.layer);
        let layer = self.to.cloned().unwrap_or_else(decides);
        format!("{}/{rel}", copies::layer_rel(ctx, &layer))
    }
}

pub fn stored(
    ctx: &Ctx,
    rel: &str,
    data: &[u8],
    copy: Option<&[u8]>,
    wish: Wish,
) -> Result<Stored, String> {
    let template = match copy {
        Some(copy) => Template::of(copy).map_err(|flaw| flaw.at("the copy in the repository"))?,
        None => Template::default(),
    };
    if !template.has_references() && wish.added.is_empty() {
        return Err(format!(
            "is listed under files.secrets, but its copy in the repository has no reference; `heimr files add {} --secret <reference>` puts one in",
            home_name(rel)
        ));
    }
    let places = template.values(data).filter(|_| wish.added.is_empty());
    let whole = places.is_some_and(|places| !Seen::open(ctx).edited(rel, data, &places));
    match copy.filter(|_| whole) {
        Some(copy) => {
            refuse_uncovered(ctx, rel, (&String::from_utf8_lossy(copy), &[]), wish)?;
            Ok(Stored {
                bytes: copy.to_vec(),
                note: None,
                held: None,
            })
        }
        None => with_placeholders(ctx, rel, data, (template, wish)),
    }
}

fn wanted(template: &Template, added: &[Reference]) -> Vec<Reference> {
    let mut references: Vec<Reference> = template.places().cloned().collect();
    for r in added {
        if !references.contains(r) {
            references.push(r.clone());
        }
    }
    references
}

fn all_kept(ctx: &Ctx, template: &Template, way: &str) -> Result<Vec<Held>, String> {
    let references = wanted(template, &[]);
    values(ctx, references.clone()).map_err(|why| {
        let gone = references.iter().any(|r| reader::gone(ctx, r));
        match gone {
            true => format!("{why}; {way}"),
            false => why,
        }
    })
}

fn unknown_lines<'t>(text: &'t str, template: &Template) -> Vec<&'t str> {
    let plain = template.plain_lines();
    let lines = text.split(LINE_ENDS);
    lines.filter(|line| !plain.contains(line)).collect()
}

fn still_kept(
    ctx: &Ctx,
    text: &str,
    template: Template,
    added: &[Reference],
) -> Result<(Template, Vec<Held>), String> {
    let mut held = Vec::new();
    let mut dropped = Vec::new();
    for reference in template.references() {
        if added.contains(&reference) {
            continue;
        }
        let lines = unknown_lines(text, &template);
        match reader::read(ctx, &reference) {
            Ok(value) if lines.iter().any(|l| l.contains(value.text())) => {
                held.push(Held { reference, value })
            }
            Err(why) if !reader::gone(ctx, &reference) => return Err(why),
            _ => dropped.push(reference),
        }
    }
    held.extend(values(ctx, wanted(&Template::default(), added))?);
    Ok((template.without(&dropped), held))
}

fn too_few(text: &str, held: &[Held], template: &Template) -> bool {
    let lines = unknown_lines(text, template);
    held.iter().any(|h| {
        let value = h.value.text();
        let there: usize = lines.iter().map(|l| l.matches(value).count()).sum();
        there < held.iter().filter(|o| o.value.text() == value).count()
    })
}

fn all_put_back(
    ctx: &Ctx,
    text: &str,
    template: &Template,
    (rel, wish): (&str, Wish),
) -> Result<(String, Vec<Held>), String> {
    let way = wish.other_way(ctx, rel);
    let held = all_kept(ctx, template, &way)?;
    let stored = template::with_references(text, &held, template).map_err(|why| {
        let gone = !held.iter().any(|h| text.contains(h.value.text()));
        if gone && only_variables_left(ctx, text, template) {
            return none_left(ctx, rel, None);
        }
        match too_few(text, &held, template) {
            true if Seen::open(ctx).left_in(rel, &[text], &held).is_some() => {
                format!("{why}; {}", wish.after_a_new_value(ctx, rel))
            }
            true => format!("{why}; {way}"),
            false => why,
        }
    })?;
    Ok((stored, held))
}

fn only_variables_left(ctx: &Ctx, text: &str, template: &Template) -> bool {
    let copy = template.source();
    let free = &ctx.desired.files_not_secret;
    let texts = Texts {
        copy: &copy,
        also_known: "",
        stored: text,
    };
    !text.contains(template::OPEN) && lines_to_ask_about(&texts, free).is_empty()
}

fn put_back(
    ctx: &Ctx,
    text: &str,
    (rel, template, wish): (&str, Template, Wish),
) -> Result<(String, Template, Vec<Held>), String> {
    if wish.drops_references() {
        let (template, held) = still_kept(ctx, text, template, wish.added)?;
        let stored = template::with_references(text, &held, &template)?;
        return Ok((stored, template, held));
    }
    let (stored, held) = all_put_back(ctx, text, &template, (rel, wish))?;
    Ok((stored, template, held))
}

fn copy_to_compare(ctx: &Ctx, rel: &str, to: Option<&Layer>) -> Option<String> {
    let own = to.map(|layer| copies::copy_in(ctx, layer, rel));
    let own = own.filter(|c| c.link.is_none());
    let own = own.and_then(|c| ctx.sys.read(&c.path).ok()?);
    let copy = own.or_else(|| deciding_copy(ctx, rel))?;
    Some(String::from_utf8_lossy(&copy).into_owned())
}

fn refuse_uncovered(
    ctx: &Ctx,
    rel: &str,
    (stored, held): (&str, &[Held]),
    wish: Wish,
) -> Result<(), String> {
    let Some(copy) = copy_to_compare(ctx, rel, wish.to) else {
        return Ok(());
    };
    let also_known = held.iter().fold(String::new(), |all, h| {
        let placeholder = template::placeholder(&h.reference);
        let filled = copy.lines().filter(|l| l.contains(h.value.text()));
        let lines = filled.map(|l| l.replace(h.value.text(), &placeholder));
        lines.fold(all, |all, line| format!("{all}\n{line}"))
    });
    let texts = Texts {
        copy: &copy,
        also_known: &also_known,
        stored,
    };
    let asked = lines_to_ask_about(&texts, &ctx.desired.files_not_secret);
    if !asked.is_empty() && !person(ctx) {
        return Err(NO_PERSON.into());
    }
    let way = || {
        let command = wish.command(ctx, rel);
        format!("{command} puts a reference there")
    };
    let agreed = match question::mode(ctx) {
        _ if asked.is_empty() => true,
        Text::Rehearsed | Text::Allowed => true,
        Text::Asked => question::agreed(ctx, &home_name(rel), (&asked, stored))?,
        Text::Refused => {
            return Err(format!(
                "{}; if there is one, {}; if not, the same command with `{ALLOW_TEXT}` stores the text as it is",
                question::doubt(&asked),
                way()
            ))
        }
    };
    match agreed {
        true => Ok(()),
        false => Err(format!(
            "the text was left out, so the file remains unchanged in the repository; for a real secret, {}",
            way()
        )),
    }
}

fn none_left(ctx: &Ctx, rel: &str, to: Option<&Layer>) -> String {
    let first = match to {
        Some(layer) => format!("put \"-{rel}\" into the files.secrets of {}", layer.label()),
        None => format!("remove {rel} from files.secrets in {CONFIG_FILE}"),
    };
    format!(
        "holds no value of a reference any more, and files.secrets lists it; {first}, then `heimr files add {} --plain{}` stores it without references",
        home_name(rel),
        to_option(ctx, to)
    )
}

fn with_placeholders(
    ctx: &Ctx,
    rel: &str,
    data: &[u8],
    (template, wish): (Template, Wish),
) -> Result<Stored, String> {
    let text = std::str::from_utf8(data)
        .ok()
        .filter(|_| data.len() <= LARGEST_COPY)
        .ok_or(
            "is not UTF-8 text of at most 1 MiB, and heimr puts references only into such files",
        )?;
    if let Some(why) = Seen::open(ctx).damage() {
        return Err(why);
    }
    if !person(ctx) {
        return Err(NO_PERSON.into());
    }
    let places = wanted(&template, wish.added).len();
    let copy = template.source();
    let (stored, template, held) = put_back(ctx, text, (rel, template, wish))?;
    if held.is_empty() {
        let none = none_left(ctx, rel, wish.to);
        let free = &ctx.desired.files_not_secret;
        let texts = Texts {
            copy: &copy,
            also_known: "",
            stored: &stored,
        };
        let asked = lines_to_ask_about(&texts, free);
        return Err(match asked.is_empty() {
            true => none,
            false => format!(
                "{}; if there is one, {} puts a reference there; if not, the file {none}",
                question::doubt(&asked),
                wish.command(ctx, rel)
            ),
        });
    }
    let lines = template::new_lines(text, &held, &template);
    let mut notes = refuse_leftovers(ctx, rel, &lines, &held)?;
    refuse_others(ctx, rel, &lines, (&held, &template))?;
    let check = Template::parse(&stored).map_err(|flaw| flaw.why)?;
    if let Some(why) = leftover::exposed(rel, &check) {
        return Err(why);
    }
    refuse_uncovered(ctx, rel, (&stored, &held), wish)?;
    let more = check.places().count().saturating_sub(places);
    if more > 0 && template.has_references() {
        notes.push(format!(
            "the value of a reference is in {} than in the copy so far, and the copy now has the reference there too",
            crate::output::n(more, "more place", "more places")
        ));
    }
    Ok(Stored {
        bytes: stored.into_bytes(),
        note: (!notes.is_empty()).then(|| notes.join("; ")),
        held: Some(held),
    })
}

fn refuse_others(
    ctx: &Ctx,
    rel: &str,
    lines: &[&str],
    (held, template): (&[Held], &Template),
) -> Result<(), String> {
    let names = Seen::open(ctx).found(None, lines, held);
    if names.is_empty() {
        return Ok(());
    }
    let copy = template.references();
    let given: Vec<&Reference> = held.iter().map(|h| &h.reference).collect();
    let mut added: Vec<&Reference> = Vec::new();
    for r in given {
        if !copy.contains(r) && !added.contains(&r) {
            added.push(r);
        }
    }
    Err(taken(rel, &names, &added))
}

fn refuse_leftovers(
    ctx: &Ctx,
    rel: &str,
    lines: &[&str],
    held: &[Held],
) -> Result<Vec<String>, String> {
    let refused = |name: &str| {
        Err(format!(
            "still has a value of {name} where the copy in the repository has no reference; remove it from the file, or let `heimr apply files {}` write the repository's copy; {}",
            home_name(rel),
            if_no_secret(&[name.to_string()])
        ))
    };
    let seen = Seen::open(ctx);
    if let Some(name) = seen.left_in(rel, lines, held) {
        return refused(&name);
    }
    let mut notes = Vec::new();
    for name in seen.names(rel) {
        let reference = Reference::parse(&name).ok();
        let Some(r) = reference.filter(|r| held.iter().all(|h| h.reference != *r)) else {
            continue;
        };
        let value = match reader::read(ctx, &r) {
            Ok(value) => value,
            Err(_) if reader::gone(ctx, &r) => {
                notes.push(format!(
                    "{name}, which heimr filled in here earlier, no longer exists; no value heimr wrote for it is left in the file without a reference"
                ));
                continue;
            }
            Err(why) => {
                return Err(format!(
                    "heimr filled in {name} here earlier and cannot determine whether its value is still in the file: {why}; run the command again once heimr can read it, or let `heimr apply files {}` write the repository's copy, which drops the local edits",
                    home_name(rel)
                ))
            }
        };
        let value = value.text();
        let bare = |line: &&str| {
            let mut found = line.match_indices(value);
            found.any(|(at, _)| !seen::covered(line, (at, value.len()), held))
        };
        if lines.iter().any(bare) {
            return refused(&name);
        }
    }
    Ok(notes)
}

pub fn seal_of(ctx: &Ctx, data: &[u8]) -> Option<String> {
    Seen::open(ctx).known_seal(data)
}

pub fn forget(ctx: &Ctx, rel: &str) {
    Seen::open(ctx).forget(rel);
}

pub fn count(ctx: &Ctx, copy: &Path) -> Option<usize> {
    let bytes = ctx.sys.read(copy).ok().flatten()?;
    Some(Template::of(&bytes).ok()?.places().count())
}
