use crate::areas::files::{quoted_home, sha256};
use crate::ctx::Ctx;
use crate::model::EntryId;
use crate::secrets::filler::is_filler;
use crate::secrets::lookup::is_an_edit;
use crate::secrets::template::{apart, placeholders, Held, Reference, LINE_ENDS, SHORTEST_VALUE};
use crate::ui;
use crate::unicode::composed;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

const BLOCK: usize = 64;
const KEY: usize = 32;
const LARGEST_STORE: usize = 4 * 1024 * 1024;
const SPREAD: u64 = 0x9E37_79B9_7F4A_7C15;
const MOST_RETIRED: usize = 500;
const ASIDE: &str = ".damaged";
const NEVER_IN_A_VALUE: [char; 2] = ['\0', char::REPLACEMENT_CHARACTER];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    reference: String,
    seal: String,
    length: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    observed: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    filler: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<u16>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Fact {
    copy: String,
    seal: String,
    #[serde(default)]
    values: Vec<Mark>,
}

impl Mark {
    fn id(&self) -> (&str, &str) {
        (&self.reference, &self.seal)
    }
}

type Facts = BTreeMap<String, BTreeMap<String, Fact>>;

fn marks_in(files: &Facts) -> impl Iterator<Item = &Mark> {
    let facts = files.values().flat_map(BTreeMap::values);
    facts.flat_map(|f| &f.values)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Stored {
    key: String,
    #[serde(default)]
    files: Facts,
    #[serde(default)]
    retired: Vec<Mark>,
}

enum Kept {
    Missing,
    Broken(String),
    Usable(Stored),
}

impl Kept {
    fn at(ctx: &Ctx, file: &Path) -> Kept {
        let place = ui::tilde(&ctx.home, file);
        let damaged = |how: &str| {
            let name = quoted_home(&place);
            let (whose, heimr) = whose(ctx, file);
            Kept::Broken(format!(
                "heimr notes in {place} which values it filled in{whose}, and that file {how}, so heimr cannot determine where one of them is; `mv {name} {name}{ASIDE} && {heimr} files refresh` puts it aside and notes the values again"
            ))
        };
        let bytes = match ctx.sys.read(file) {
            Ok(Some(bytes)) => bytes,
            Ok(None) if !ctx.sys.exists(file) => return Kept::Missing,
            _ => return damaged("cannot be read"),
        };
        if bytes.len() > LARGEST_STORE {
            return damaged("is larger than heimr ever writes it");
        }
        let stored = serde_json::from_slice(&bytes).ok();
        let Some(stored) = stored.filter(|s: &Stored| usable_key(&s.key)) else {
            return damaged("is damaged");
        };
        match closed(ctx, file) {
            true => Kept::Usable(stored),
            false => Kept::Broken(format!(
                "others can read {place}, where heimr notes which values it filled in, and heimr could not change that; `chmod 600 {}` does",
                quoted_home(&place)
            )),
        }
    }
}

fn whose(ctx: &Ctx, file: &Path) -> (String, String) {
    let state = file.with_extension(ctx.state_path.extension().unwrap_or_default());
    let project = (file != path(ctx)).then(|| crate::projects::with_state(ctx.sys, &state));
    match project {
        None => (String::new(), "heimr".into()),
        Some(Some(other)) => (format!(" for the project {}", other.name), other.command),
        Some(None) => (
            " for another project".into(),
            "heimr --repo <folder>".into(),
        ),
    }
}

fn only_put_aside(ctx: &Ctx, file: &Path) -> String {
    let (whose, heimr) = whose(ctx, file);
    let place = ui::tilde(&ctx.home, file);
    format!(
        "heimr noted in {place} which values it filled in{whose}, and that file was put aside, so heimr cannot determine where one of them is; `{heimr} files refresh` notes the values again"
    )
}

fn put_aside(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    name.push(ASIDE);
    name.into()
}

fn closed(ctx: &Ctx, file: &Path) -> bool {
    let open = || ctx.sys.mode_of(file).filter(|m| m & 0o077 != 0);
    let Some(mode) = open() else {
        return true;
    };
    let _ = ctx.sys.run("chmod", &["600", &file.to_string_lossy()]);
    let done = open().is_none();
    if done {
        ui::warn(&format!(
            "{} had the mode {:o}, so others could read what heimr notes there about secrets; heimr set it to 600",
            ui::tilde(&ctx.home, file),
            mode & 0o777
        ));
    }
    done
}

type Seals<'m> = HashMap<&'m str, Vec<(&'m str, &'m Mark)>>;

struct Hmac {
    inner: Sha256,
    outer: Sha256,
}

impl Hmac {
    fn new(key: &[u8]) -> Hmac {
        let mut block = [0u8; BLOCK];
        if key.len() > BLOCK {
            block[..32].copy_from_slice(&Sha256::digest(key));
        } else {
            block[..key.len()].copy_from_slice(key);
        }
        let started = |pad: u8| Sha256::new().chain_update(block.map(|b| b ^ pad));
        Hmac {
            inner: started(0x36),
            outer: started(0x5c),
        }
    }

    fn of(&self, data: &[u8]) -> [u8; 32] {
        let inner = self.inner.clone().chain_update(data).finalize();
        self.outer.clone().chain_update(inner).finalize().into()
    }
}

#[derive(Clone, Copy)]
struct Rolling(u64);

impl Rolling {
    fn of(hmac: &Hmac) -> Rolling {
        let bytes = hmac.of(b"rolling");
        let start = bytes.iter().take(8);
        let number = start.fold(0u64, |all, b| all << 8 | u64::from(*b));
        Rolling(number & !7 | 5)
    }

    fn next(self, sum: u64, byte: u8) -> u64 {
        sum.wrapping_mul(self.0).wrapping_add(u64::from(byte) + 1)
    }

    fn sum(self, bytes: &[u8]) -> u64 {
        bytes.iter().fold(0, |sum, b| self.next(sum, *b))
    }

    fn weight(self, length: usize) -> u64 {
        (0..length).fold(1, |all, _| u64::wrapping_mul(all, self.0))
    }

    fn check(sum: u64) -> u16 {
        (sum.wrapping_mul(SPREAD) >> 48) as u16
    }
}

fn likely<'t>(
    text: &'t str,
    length: usize,
    rolling: Rolling,
    checks: Option<&[u16]>,
) -> Vec<(usize, &'t str)> {
    let ends = |c: char| LINE_ENDS.contains(&c) || NEVER_IN_A_VALUE.contains(&c);
    let start = text.as_ptr() as usize;
    let weight = rolling.weight(length);
    let mut out = Vec::new();
    for part in text.split(ends).filter(|part| part.len() >= length) {
        let from = part.as_ptr() as usize - start;
        let bytes = part.as_bytes();
        let mut sum = rolling.sum(&bytes[..length]);
        for (at, first) in bytes.iter().enumerate() {
            if checks.is_none_or(|all| all.contains(&Rolling::check(sum))) {
                out.extend(part.get(at..at + length).map(|text| (from + at, text)));
            }
            let Some(next) = bytes.get(at + length) else {
                break;
            };
            let gone = weight.wrapping_mul(u64::from(*first) + 1);
            sum = rolling.next(sum, *next).wrapping_sub(gone);
        }
    }
    out
}

fn checks<'m>(marks: impl Iterator<Item = &'m Mark>) -> Option<Vec<u16>> {
    marks.map(|m| m.check).collect()
}

impl Stored {
    fn retire(&mut self, before: &Facts) {
        let live: HashSet<(&str, &str)> = marks_in(&self.files).map(Mark::id).collect();
        let long = marks_in(before).filter(|m| m.length >= SHORTEST_VALUE && !m.filler);
        let gone: Vec<Mark> = long.filter(|m| !live.contains(&m.id())).cloned().collect();
        for mut mark in gone {
            if let Some(at) = self.retired.iter().position(|m| m.id() == mark.id()) {
                mark.observed &= self.retired.remove(at).observed;
            }
            self.retired.push(mark);
        }
        self.retired.sort_by_key(|m| !m.observed);
        let extra = self.retired.len().saturating_sub(MOST_RETIRED);
        self.retired.drain(..extra);
    }

    fn marks(&self, rel: &str) -> impl Iterator<Item = &Mark> {
        let facts = self.files.get(&spelling(rel));
        facts
            .into_iter()
            .flat_map(BTreeMap::values)
            .flat_map(|f| &f.values)
    }

    fn mark(&self, (reference, value): (&Reference, &str), observed: bool) -> Mark {
        let hmac = Hmac::new(self.key.as_bytes());
        let sum = Rolling::of(&hmac).sum(value.as_bytes());
        Mark {
            reference: reference.to_string(),
            seal: hex(&hmac.of(value.as_bytes())),
            check: Some(Rolling::check(sum)),
            length: value.len(),
            observed,
            filler: observed && is_filler(value),
        }
    }

    fn places<'t>(&self, mark: &'t Mark, text: &'t str) -> impl Iterator<Item = usize> + 't {
        let hmac = Hmac::new(self.key.as_bytes());
        let checks = checks([mark].into_iter());
        likely(text, mark.length, Rolling::of(&hmac), checks.as_deref())
            .into_iter()
            .filter(move |(_, part)| hex(&hmac.of(part.as_bytes())) == mark.seal)
            .map(|(at, _)| at)
    }

    fn still_there(&self, mark: &Mark, texts: &[&str], held: &[Held]) -> bool {
        texts.iter().any(|text| {
            let mut places = self.places(mark, text);
            places.any(|at| bare(mark, (text, at), held))
        })
    }

    fn found(&self, own: Option<&str>, texts: &[&str], held: &[Held]) -> Vec<String> {
        let own = own.map(spelling);
        let mut wanted: BTreeMap<usize, Seals> = BTreeMap::new();
        for mark in &self.retired {
            let of = wanted.entry(mark.length).or_default();
            of.entry(&mark.seal).or_default().push(("", mark));
        }
        for (file, facts) in &self.files {
            let mine = own.as_ref() == Some(file);
            let least = if mine { 1 } else { SHORTEST_VALUE };
            for mark in facts.values().flat_map(|f| &f.values) {
                if mark.length >= least && (mine || !mark.filler) {
                    let of = wanted.entry(mark.length).or_default();
                    of.entry(&mark.seal).or_default().push((file, mark));
                }
            }
        }
        let hmac = Hmac::new(self.key.as_bytes());
        let rolling = Rolling::of(&hmac);
        let mut out = Vec::new();
        for (length, seals) in &wanted {
            let checks = checks(seals.values().flatten().map(|(_, mark)| *mark));
            for text in texts {
                for (at, part) in likely(text, *length, rolling, checks.as_deref()) {
                    let Some(marks) = seals.get(hex(&hmac.of(part.as_bytes())).as_str()) else {
                        continue;
                    };
                    let told = |file: &str| own.as_deref() == Some(file) || telling(text, at, part);
                    let left = marks
                        .iter()
                        .filter(|(file, mark)| told(file) && bare(mark, (text, at), held));
                    out.extend(left.map(|(_, mark)| mark.reference.clone()));
                }
            }
        }
        out
    }
}

fn bare(mark: &Mark, (text, at): (&str, usize), held: &[Held]) -> bool {
    let part = &text[at..at + mark.length];
    if mark.observed && is_an_edit(part) {
        return false;
    }
    let around = mark.observed && held.iter().any(|h| part.contains(h.value.text()));
    !around && !covered(text, (at, mark.length), held)
}

fn telling(text: &str, at: usize, part: &str) -> bool {
    let long = part.chars().count() >= SHORTEST_VALUE;
    long && (!part.chars().all(char::is_alphabetic) || apart(text, at, part.len()))
}

pub struct Seen<'a> {
    ctx: &'a Ctx<'a>,
    stored: Option<Stored>,
    broken: Option<String>,
}

pub fn path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("secrets")
}

pub fn spelling(rel: &str) -> String {
    composed(rel).to_lowercase()
}

fn hex(bytes: &[u8]) -> String {
    let digit = |d: u8| char::from(b"0123456789abcdef"[usize::from(d)]);
    let digits = bytes.iter().flat_map(|b| [digit(b >> 4), digit(b & 15)]);
    digits.collect()
}

fn random_key() -> Option<String> {
    let mut key = [0u8; KEY];
    let filled = unsafe { libc::getentropy(key.as_mut_ptr().cast(), key.len()) };
    (filled == 0).then(|| hex(&key))
}

fn usable_key(key: &str) -> bool {
    key.len() == 2 * KEY && key.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn keyed(key: &[u8], data: &[u8]) -> String {
    hex(&Hmac::new(key).of(data))
}

pub fn covered(text: &str, (at, length): (usize, usize), held: &[Held]) -> bool {
    held.iter().any(|h| {
        let value = h.value.text();
        let mut found = text.match_indices(value);
        found.any(|(from, _)| from <= at && at + length <= from + value.len())
    })
}

pub struct Earlier(Option<BTreeMap<String, Fact>>);

pub fn beside(text: &str, value: &str) -> bool {
    let mut found = text.match_indices(value);
    text != value && found.any(|(at, _)| apart(text, at, value.len()))
}

impl<'a> Seen<'a> {
    pub fn open(ctx: &'a Ctx<'a>) -> Self {
        let (stored, broken) = match Kept::at(ctx, &path(ctx)) {
            Kept::Missing => (None, None),
            Kept::Broken(why) => (None, Some(why)),
            Kept::Usable(stored) => (Some(stored), None),
        };
        Seen {
            ctx,
            stored,
            broken,
        }
    }

    pub fn damage(&self) -> Option<String> {
        let theirs = || {
            let broken = |kept| match kept {
                Kept::Broken(why) => Some(why),
                _ => None,
            };
            self.others().into_iter().find_map(broken)
        };
        self.broken.clone().or_else(theirs)
    }

    pub fn trouble(&self) -> Option<String> {
        self.damage().or_else(|| self.not_noted())
    }

    fn not_noted(&self) -> Option<String> {
        let ctx = self.ctx;
        let listed = ctx.desired.files_secrets.iter();
        let unknown: Vec<&String> = listed.filter(|rel| !self.knows(rel)).collect();
        if unknown.is_empty() {
            return None;
        }
        let state = crate::state::State::load(ctx.sys, &ctx.state_path).ok()?;
        let filled_in = |rel: &&&String| {
            let last = state.get(&EntryId::File(rel.to_string()).key());
            let last = last.and_then(|v| v.strip_prefix("sha256:")?.split(' ').next());
            let copy = super::deciding_copy(ctx, rel).unwrap_or_default();
            let mac = || ctx.sys.read(&ctx.home.join(rel)).ok().flatten();
            let refers = !placeholders(&copy).is_empty();
            refers && last.is_some_and(|last| mac().is_some_and(|mac| sha256(&mac) != last))
        };
        let rel = unknown.iter().find(filled_in)?;
        Some(format!(
            "heimr filled values into ~/{rel} and has no notes about them any more, so it cannot determine where one of them is; `heimr files refresh` notes them again"
        ))
    }

    pub fn start_after_putting_aside(ctx: &'a Ctx<'a>) {
        let file = path(ctx);
        if !ctx.sys.exists(&file) && ctx.sys.exists(&put_aside(&file)) {
            Seen::open(ctx).seal(b"");
        }
    }

    fn save(&self) -> bool {
        let Some(stored) = &self.stored else {
            return false;
        };
        let file = path(self.ctx);
        let written = serde_json::to_vec_pretty(stored)
            .is_ok_and(|bytes| self.ctx.sys.write(&file, &bytes, Some(0o600)).is_ok());
        written && self.ctx.sys.mode_of(&file).is_some_and(|m| m & 0o077 == 0)
    }

    pub fn seal(&mut self, data: &[u8]) -> Option<String> {
        if self.stored.is_none() && self.broken.is_none() {
            self.stored = random_key().map(|key| Stored {
                key,
                ..Stored::default()
            });
            if !self.save() {
                self.stored = None;
            }
        }
        self.known_seal(data)
    }

    pub fn known_seal(&self, data: &[u8]) -> Option<String> {
        let stored = self.stored.as_ref()?;
        Some(keyed(stored.key.as_bytes(), data))
    }

    fn fact(&self, rel: &str) -> Option<&Fact> {
        let facts = self.stored.as_ref()?.files.get(&spelling(rel))?;
        facts.get(&self.ctx.machine)
    }

    pub fn copy_of(&self, rel: &str, data: &[u8]) -> Option<String> {
        let fact = self.fact(rel)?;
        (self.known_seal(data)? == fact.seal).then(|| fact.copy.clone())
    }

    pub fn filled_from(&self, rel: &str, data: &[u8]) -> Option<String> {
        let own = self.fact(rel)?.values.iter().all(|m| !m.observed);
        self.copy_of(rel, data).filter(|_| own)
    }

    pub fn knows(&self, rel: &str) -> bool {
        let stored = self.stored.as_ref();
        stored.is_some_and(|s| s.files.contains_key(&spelling(rel)))
    }

    pub fn names(&self, rel: &str) -> Vec<String> {
        let marks = self.fact(rel).into_iter().flat_map(|f| &f.values);
        let mut names: Vec<String> = marks.map(|m| m.reference.clone()).collect();
        names.retain(|name| self.secret(name));
        names.sort();
        names.dedup();
        names
    }

    fn others(&self) -> Vec<Kept> {
        let own = path(self.ctx);
        let folder = own.parent().map(Path::to_path_buf).unwrap_or_default();
        let found = self.ctx.sys.list_dir(&folder).unwrap_or_default();
        let kind = self.ctx.state_path.extension().unwrap_or_default();
        let known = |p: &Path| self.ctx.sys.exists(&p.with_extension(kind));
        let theirs =
            |p: &Path| p.extension() == own.extension() && p.file_name() != own.file_name();
        let kept = found.iter().filter(|p| theirs(p));
        let kept = kept.map(|p| (p.clone(), Kept::at(self.ctx, p)));
        let aside = found.iter().filter_map(|p| {
            let file = PathBuf::from(p.to_str()?.strip_suffix(ASIDE)?);
            (theirs(&file) && !found.contains(&file)).then(|| {
                let missing = Kept::Broken(only_put_aside(self.ctx, &file));
                (file, missing)
            })
        });
        kept.chain(aside)
            .filter(|(p, kept)| !matches!(kept, Kept::Broken(_)) || known(p))
            .map(|(_, kept)| kept)
            .collect()
    }

    fn everywhere(&self) -> Vec<Stored> {
        let theirs = self.others().into_iter().filter_map(|kept| match kept {
            Kept::Usable(stored) => Some(stored),
            _ => None,
        });
        self.stored.clone().into_iter().chain(theirs).collect()
    }

    pub fn left_in(&self, rel: &str, texts: &[&str], held: &[Held]) -> Option<String> {
        self.everywhere().iter().find_map(|stored| {
            let mut marks = stored.marks(rel);
            marks
                .find(|m| self.secret(&m.reference) && stored.still_there(m, texts, held))
                .map(|m| m.reference.clone())
        })
    }

    pub fn found(&self, own: Option<&str>, texts: &[&str], held: &[Held]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for stored in self.everywhere() {
            out.extend(stored.found(own, texts, held));
        }
        out.retain(|name| self.secret(name));
        out.sort();
        out.dedup();
        out
    }

    fn secret(&self, name: &str) -> bool {
        let free = &self.ctx.desired.files_not_secret;
        free.iter().all(|listed| listed != name)
    }

    pub fn is_empty(&self) -> bool {
        let empty = |s: &Stored| s.files.is_empty() && s.retired.is_empty();
        self.everywhere().iter().all(empty)
    }

    fn has_text_beside(&self, rel: &str, places: &[(&Reference, &str)]) -> bool {
        let (Some(stored), Some(fact)) = (&self.stored, self.fact(rel)) else {
            return false;
        };
        let written = fact.values.iter().filter(|m| !m.observed);
        written.into_iter().any(|m| {
            let mut mine = places.iter().filter(|(r, _)| r.text() == m.reference);
            mine.any(|(_, text)| {
                text.len() > m.length && stored.places(m, text).any(|at| apart(text, at, m.length))
            })
        })
    }

    pub fn edited(&self, rel: &str, data: &[u8], places: &[(&Reference, &str)]) -> bool {
        let mut texts = places.iter().map(|(_, text)| text);
        self.filled_from(rel, data).is_none()
            && (texts.any(|text| is_an_edit(text)) || self.has_text_beside(rel, places))
    }

    fn change(&mut self, act: impl FnOnce(&mut Stored)) -> bool {
        self.update(|stored| {
            let before = stored.files.clone();
            act(stored);
            stored.retire(&before);
        })
    }

    fn update(&mut self, act: impl FnOnce(&mut Stored)) -> bool {
        match Kept::at(self.ctx, &path(self.ctx)) {
            Kept::Usable(now) => self.stored = Some(now),
            Kept::Broken(_) => return false,
            Kept::Missing => {}
        }
        let Some(before) = self.stored.clone() else {
            return false;
        };
        if let Some(stored) = &mut self.stored {
            act(stored);
            if stored.files == before.files {
                return true;
            }
        }
        self.save()
    }

    pub fn expect(&mut self, rel: &str, held: &[Held]) -> Option<Earlier> {
        let machine = self.ctx.machine.clone();
        self.seal(b"")?;
        let earlier = Earlier(self.stored.as_ref()?.files.get(&spelling(rel)).cloned());
        self.change(|stored| {
            let new: Vec<Mark> = held
                .iter()
                .map(|h| stored.mark((&h.reference, h.value.text()), false))
                .collect();
            let facts = stored.files.entry(spelling(rel)).or_default();
            let fact = facts.entry(machine).or_default();
            for mark in new {
                if !fact.values.contains(&mark) {
                    fact.values.push(mark);
                }
            }
        })
        .then_some(earlier)
    }

    pub fn restore(&mut self, rel: &str, Earlier(facts): Earlier) {
        self.update(|stored| {
            match facts {
                Some(facts) => stored.files.insert(spelling(rel), facts),
                None => stored.files.remove(&spelling(rel)),
            };
        });
    }

    pub fn wrote(&mut self, rel: &str, (copy, data): (&str, &[u8]), held: &[Held]) {
        let Some(seal) = self.seal(data) else {
            return;
        };
        let machine = self.ctx.machine.clone();
        self.change(|stored| {
            let mut values: Vec<Mark> = Vec::new();
            for h in held {
                let mark = stored.mark((&h.reference, h.value.text()), false);
                if !values.contains(&mark) {
                    values.push(mark);
                }
            }
            let fact = Fact {
                copy: copy.to_string(),
                seal,
                values,
            };
            let facts = BTreeMap::from([(machine, fact)]);
            stored.files.insert(spelling(rel), facts);
        });
    }

    pub fn noticed(
        &mut self,
        rel: &str,
        (copy, data): (&str, &[u8]),
        places: &[(&Reference, &str)],
    ) {
        let Some(seal) = self.seal(data) else {
            return;
        };
        let machine = self.ctx.machine.clone();
        let texts: Vec<&str> = places.iter().map(|(_, text)| *text).collect();
        self.change(|stored| {
            let mut values: Vec<Mark> = Vec::new();
            for mark in stored.marks(rel) {
                if !values.contains(mark) && stored.still_there(mark, &texts, &[]) {
                    values.push(mark.clone());
                }
            }
            for place in places {
                let mark = stored.mark(*place, true);
                if !values.iter().any(|m| m.seal == mark.seal) {
                    values.push(mark);
                }
            }
            let fact = Fact {
                copy: copy.to_string(),
                seal,
                values,
            };
            let facts = stored.files.entry(spelling(rel)).or_default();
            facts.insert(machine, fact);
        });
    }

    pub fn names_mac(&self, name: &str) -> bool {
        let stored = self.stored.as_ref();
        stored.is_some_and(|s| s.files.values().any(|facts| facts.contains_key(name)))
    }

    pub fn rename_mac(&mut self, old: &str, new: &str) -> bool {
        self.change(|stored| {
            for facts in stored.files.values_mut() {
                if let Some(fact) = facts.remove(old) {
                    facts.insert(new.to_string(), fact);
                }
            }
        })
    }

    pub fn forget(&mut self, rel: &str) {
        if self.knows(rel) {
            self.change(|stored| {
                stored.files.remove(&spelling(rel));
            });
        }
    }
}
