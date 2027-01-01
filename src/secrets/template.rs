use crate::output::n;
use crate::secrets::reader::Value;
use std::collections::HashSet;
use std::sync::Arc;

pub const OPEN: &str = "{{secret ";
const MARK: &str = "{{secret";
pub const CLOSE: &str = "}}";
pub const LARGEST_COPY: usize = 1024 * 1024;
pub const MOST_PLACES: usize = 64;
const LONGEST_REFERENCE: usize = 512;
pub const SHORTEST_VALUE: usize = 8;

pub const LINE_ENDS: [char; 2] = ['\n', '\r'];

pub fn without_end(line: &str) -> &str {
    line.trim_end_matches(LINE_ENDS)
}

const EXAMPLES: &str = "op://vault/item/field or keychain://service/account";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    OnePassword,
    Keychain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    text: String,
    pub kind: Kind,
    pub parts: Vec<String>,
}

impl std::fmt::Display for Reference {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl Reference {
    pub fn parse(text: &str) -> Result<Reference, String> {
        if text.len() > LONGEST_REFERENCE {
            return Err(format!(
                "a reference is at most {LONGEST_REFERENCE} characters long"
            ));
        }
        let Some((scheme, rest)) = text.split_once("://") else {
            return Err(format!("{text:?} is not a reference; write {EXAMPLES}"));
        };
        let (kind, parts) = match scheme {
            "op" => (Kind::OnePassword, one_password(text, rest)?),
            "keychain" => (Kind::Keychain, keychain(text, rest)?),
            _ => {
                return Err(format!(
                    "{scheme:?} is not a kind of reference heimr reads; write {EXAMPLES}"
                ))
            }
        };
        Ok(Reference {
            text: text.to_string(),
            kind,
            parts,
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

fn one_password(text: &str, rest: &str) -> Result<Vec<String>, String> {
    let parts: Vec<&str> = rest.split('/').collect();
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_. ".contains(c);
    let usable = |p: &&str| !p.is_empty() && p.trim() == *p && p.chars().all(plain);
    if !(3..=4).contains(&parts.len()) || !parts.iter().all(usable) {
        return Err(format!(
            "{text:?} is not op://vault/item/field or op://vault/item/section/field; the names take letters, digits, spaces and - _ . only, and 1Password's own IDs stand in for all other names"
        ));
    }
    Ok(parts.into_iter().map(String::from).collect())
}

fn keychain(text: &str, rest: &str) -> Result<Vec<String>, String> {
    let wrong = || {
        format!(
            "{text:?} is not keychain://service/account; write every character except letters, digits and - _ . ~ + : = , as %20 and the like"
        )
    };
    let (service, account) = rest.split_once('/').ok_or_else(wrong)?;
    let decoded = [(service, ""), (account, "@")].map(|(part, also)| decoded(part, also));
    decoded
        .into_iter()
        .collect::<Option<Vec<String>>>()
        .ok_or_else(wrong)
}

fn decoded(part: &str, also: &str) -> Option<String> {
    let mut out = Vec::with_capacity(part.len());
    let mut bytes = part.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            let hex = std::str::from_utf8(&digits).ok()?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            out.push(u8::from_str_radix(hex, 16).ok()?);
        } else if b.is_ascii_alphanumeric()
            || b"-_.~+:=,".contains(&b)
            || also.as_bytes().contains(&b)
        {
            out.push(b);
        } else {
            return None;
        }
    }
    let name = String::from_utf8(out).ok()?;
    let usable = !name.is_empty() && !name.starts_with('-') && !name.chars().any(char::is_control);
    usable.then_some(name)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flaw {
    pub line: Option<usize>,
    pub why: String,
}

impl Flaw {
    fn whole(why: impl Into<String>) -> Flaw {
        Flaw {
            line: None,
            why: why.into(),
        }
    }

    pub fn at(&self, file: &str) -> String {
        match self.line {
            Some(line) => format!("{file}:{line}: {}", self.why),
            None => format!("{file} {}", self.why),
        }
    }
}

pub struct Line {
    literals: Vec<String>,
    references: Vec<Reference>,
}

impl Line {
    pub fn parse(text: &str) -> Result<Line, String> {
        let mut literals = Vec::new();
        let mut references = Vec::new();
        let mut literal = String::new();
        let mut rest = text;
        while let Some(at) = rest.find(MARK) {
            let after = &rest[at + MARK.len()..];
            if after.starts_with(|c: char| c.is_ascii_alphanumeric() || "_-".contains(c)) {
                literal.push_str(&rest[..at + MARK.len()]);
                rest = after;
                continue;
            }
            let Some(after) = after.strip_prefix(' ') else {
                return Err(format!(
                    "{MARK} needs a space and a reference after it; write {EXAMPLES}"
                ));
            };
            let Some(end) = after.find(CLOSE) else {
                return Err(format!(
                    "the reference that starts with {} has no closing {CLOSE} on its line",
                    MARK
                ));
            };
            literal.push_str(&rest[..at]);
            if literal.is_empty() && !references.is_empty() {
                return Err(
                    "two references touch each other; put some text between them, or heimr cannot determine where one value ends"
                        .into(),
                );
            }
            references.push(Reference::parse(&after[..end])?);
            literals.push(std::mem::take(&mut literal));
            rest = &after[end + CLOSE.len()..];
        }
        literal.push_str(rest);
        literals.push(literal);
        Ok(Line {
            literals,
            references,
        })
    }

    pub fn is_plain(&self) -> bool {
        self.references.is_empty()
    }

    pub fn references(&self) -> &[Reference] {
        &self.references
    }

    pub fn names(&self) -> Vec<(String, &Reference)> {
        let part = |c: char| c.is_alphanumeric() || c == '_';
        let last = |text: &'_ str| -> Option<(usize, usize)> {
            let end = text.trim_end_matches(|c| !part(c)).len();
            let start = text[..end].trim_end_matches(part).len();
            (start < end).then_some((start, end))
        };
        let set = |text: &str| {
            text.trim_end_matches([' ', '"', '\''])
                .ends_with([':', '='])
        };
        let before = self.literals.iter().zip(&self.references);
        before
            .filter(|(text, _)| !text.ends_with("://"))
            .flat_map(|(text, r)| {
                let own = last(text);
                let above = own.map(|(start, _)| &text[..start]).filter(|t| set(t));
                let above = above.and_then(last);
                let found = [own, above].into_iter().flatten();
                found.map(move |(start, end)| (&text[start..end], r))
            })
            .map(|(name, r)| (name.to_ascii_lowercase(), r))
            .collect()
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&Reference, &str, &Reference)> {
        let between = self.literals.iter().skip(1).map(String::as_str);
        let refs = self.references.windows(2);
        refs.zip(between).map(|(r, text)| (&r[0], text, &r[1]))
    }

    pub fn values<'t>(&self, text: &'t str) -> Option<Vec<(&Reference, &'t str)>> {
        let (first, others) = self.literals.split_first()?;
        let Some((last, between)) = others.split_last() else {
            return (text == first).then(Vec::new);
        };
        let mut rest = text
            .strip_prefix(first.as_str())?
            .strip_suffix(last.as_str())?;
        let mut out = Vec::with_capacity(self.references.len());
        for (reference, literal) in self.references.iter().zip(between) {
            let one = rest.chars().next()?.len_utf8();
            let at = one + rest[one..].find(literal.as_str())?;
            out.push((reference, &rest[..at]));
            rest = &rest[at + literal.len()..];
        }
        out.push((self.references.last()?, rest));
        (!rest.is_empty() && !rest.ends_with(LINE_ENDS)).then_some(out)
    }

    pub fn matches(&self, text: &str) -> bool {
        self.values(text).is_some()
    }

    fn texts(&self, length: impl Fn(&Reference) -> usize) -> Vec<(usize, usize)> {
        let mut at = 0;
        let mut out = Vec::with_capacity(self.literals.len());
        for (i, literal) in self.literals.iter().enumerate() {
            let end = at + without_end(literal).len();
            out.push((at, end));
            at = end + self.references.get(i).map_or(0, &length);
        }
        out
    }

    pub fn filled<'v>(&self, value: impl Fn(&Reference) -> &'v str) -> String {
        let mut out = String::new();
        for (i, literal) in self.literals.iter().enumerate() {
            out.push_str(literal);
            out.push_str(self.references.get(i).map_or("", &value));
        }
        out
    }

    pub fn source(&self) -> String {
        let mut out = String::new();
        for (i, literal) in self.literals.iter().enumerate() {
            out.push_str(literal);
            let reference = self.references.get(i).map(placeholder);
            out.push_str(&reference.unwrap_or_default());
        }
        without_end(&out).to_string()
    }

    fn joins_words(&self) -> bool {
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        self.literals
            .windows(2)
            .any(|pair| word(pair[0].chars().next_back()) || word(pair[1].chars().next()))
    }
}

#[derive(Default)]
pub struct Template {
    lines: Vec<Line>,
    joins_words: bool,
}

impl Template {
    pub fn of(copy: &[u8]) -> Result<Template, Flaw> {
        if copy.len() > LARGEST_COPY {
            return Err(Flaw::whole(
                "is larger than 1 MiB, and heimr looks for references only in smaller files",
            ));
        }
        match std::str::from_utf8(copy) {
            Ok(text) => Template::parse(text),
            Err(_) => Err(Flaw::whole(
                "is not UTF-8 text, so heimr cannot look for references in it",
            )),
        }
    }

    pub fn parse(text: &str) -> Result<Template, Flaw> {
        let mut lines = Vec::new();
        let mut number = 1;
        for part in text.split_inclusive(LINE_ENDS) {
            lines.push(Line::parse(part).map_err(|why| Flaw {
                line: Some(number),
                why,
            })?);
            number += usize::from(part.ends_with('\n'));
        }
        let joins_words = lines.iter().any(Line::joins_words);
        let template = Template { lines, joins_words };
        if template.places().count() > MOST_PLACES {
            return Err(Flaw::whole(format!(
                "holds more than {MOST_PLACES} references"
            )));
        }
        Ok(template)
    }

    pub fn without(mut self, dropped: &[Reference]) -> Template {
        let whole = |l: &Line| l.references.iter().all(|r| !dropped.contains(r));
        self.lines.retain(whole);
        self
    }

    pub fn source(&self) -> String {
        let lines: Vec<String> = self.lines.iter().map(Line::source).collect();
        lines.join("\n")
    }

    pub fn places(&self) -> impl Iterator<Item = &Reference> {
        self.lines.iter().flat_map(|l| &l.references)
    }

    pub fn references(&self) -> Vec<Reference> {
        let mut out: Vec<Reference> = Vec::new();
        for r in self.places() {
            if !out.contains(r) {
                out.push(r.clone());
            }
        }
        out
    }

    pub fn has_references(&self) -> bool {
        self.places().next().is_some()
    }

    pub fn joins_words(&self) -> bool {
        self.joins_words
    }

    pub fn values<'t>(&self, data: &'t [u8]) -> Option<Vec<(&Reference, &'t str)>> {
        let text = std::str::from_utf8(data).ok()?;
        if self.has_references() && text.contains(OPEN) {
            return None;
        }
        let mut theirs = text.split_inclusive(LINE_ENDS);
        let mut out = Vec::new();
        for line in &self.lines {
            out.extend(line.values(theirs.next()?)?);
        }
        theirs.next().is_none().then_some(out)
    }

    pub fn matches(&self, data: &[u8]) -> bool {
        self.values(data).is_some()
    }

    pub fn plain_lines(&self) -> HashSet<&str> {
        let plain = self.lines.iter().filter(|l| l.is_plain());
        plain
            .flat_map(|l| l.literals.iter().map(|text| without_end(text)))
            .collect()
    }

    pub fn filled<'v>(&self, value: impl Fn(&Reference) -> &'v str) -> String {
        self.lines.iter().map(|line| line.filled(&value)).collect()
    }
}

pub fn placeholders(copy: &[u8]) -> Vec<String> {
    if copy.len() > LARGEST_COPY {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(copy);
    text.split_inclusive(LINE_ENDS)
        .filter(|line| line.contains(OPEN))
        .filter_map(|line| Line::parse(line).ok())
        .flat_map(|line| line.references)
        .map(|r| placeholder(&r))
        .collect()
}

pub fn placeholder(r: &Reference) -> String {
    format!("{OPEN}{r}{CLOSE}")
}

pub struct Held {
    pub reference: Reference,
    pub value: Arc<Value>,
}

struct Group<'h> {
    value: &'h str,
    order: Vec<&'h Reference>,
}

impl Group<'_> {
    fn alike(&self) -> bool {
        self.order.iter().all(|r| *r == self.order[0])
    }

    fn name_for(
        &self,
        (left, placed): (usize, &[&Reference]),
        copy: &[Reference],
    ) -> Result<&Reference, String> {
        let there = |r: &Reference| placed.iter().filter(|p| **p == r).count();
        let wanted = |r: &Reference| self.order.iter().filter(|o| **o == r).count();
        let first = self.order[0];
        let known: usize = self.order.iter().map(|r| there(r)).sum();
        if left + known == 0 {
            return Err(format!(
                "the value of {} is not in the file on this Mac",
                self.names()
            ));
        }
        if self.alike() {
            let count = left + there(first);
            return match count < self.order.len() {
                false => Ok(first),
                true => Err(format!(
                    "the copy in the repository has {first} in {} places, but the file on this Mac has its value only {}",
                    self.order.len(),
                    n(count, "time", "times")
                )),
            };
        }
        let open = |r: &&&Reference| there(r) < wanted(r);
        let mut open: Vec<&Reference> = self.order.iter().filter(open).copied().collect();
        open.sort_by_key(|r| r.text());
        open.dedup();
        match (left, open.as_slice()) {
            (0, []) => Ok(first),
            (1.., [added]) if !copy.contains(added) => Ok(added),
            _ => Err(format!(
                "{} have the same value, and heimr cannot determine which place belongs to which; {}",
                self.names(),
                match copy {
                    [] => "add the file with one of them, then write the others into the copy in the repository by hand",
                    _ => "change the copy in the repository by hand",
                }
            )),
        }
    }

    fn names(&self) -> String {
        let mut names: Vec<&str> = Vec::new();
        for r in &self.order {
            if !names.contains(&r.text()) {
                names.push(r.text());
            }
        }
        names.join(" and ")
    }
}

fn grouped(held: &[Held]) -> Vec<Group<'_>> {
    let mut groups: Vec<Group> = Vec::new();
    for h in held {
        match groups.iter_mut().find(|g| g.value == h.value.text()) {
            Some(g) => g.order.push(&h.reference),
            None => groups.push(Group {
                value: h.value.text(),
                order: vec![&h.reference],
            }),
        }
    }
    groups.sort_by_key(|g| std::cmp::Reverse(g.value.len()));
    groups
}

#[derive(Clone, Copy)]
enum Piece<'t> {
    Kept(&'t str),
    Text(&'t str),
    Place(usize),
    Own(usize),
    Set(&'t Reference),
}

enum Part<'c> {
    Known,
    Own(&'c Line),
    More(&'c Line, Vec<(usize, usize)>),
    New,
}

fn sorted<'c, 't>(text: &'t str, held: &[Held], copy: &'c Template) -> Vec<(Part<'c>, &'t str)> {
    let known = copy.plain_lines();
    let there = copy.references();
    let given = held.iter().filter(|h| !there.contains(&h.reference));
    let given: Vec<&str> = given.map(|h| h.value.text()).collect();
    let takes_one = |line: &str, (from, to): (usize, usize)| {
        given.iter().any(|value| line[from..to].contains(value))
    };
    let value = |r: &Reference| {
        let of = held.iter().find(|h| h.reference == *r);
        of.map_or("", |h| h.value.text())
    };
    let own: Vec<(String, &Line)> = copy
        .lines
        .iter()
        .filter(|l| !l.is_plain())
        .map(|l| (without_end(&l.filled(value)).to_string(), l))
        .collect();
    let with_more = |text: &str, line: &'c Line| {
        let texts = line.texts(|r| value(r).len());
        match texts.iter().any(|part| takes_one(text, *part)) {
            true => Part::More(line, texts),
            false => Part::Own(line),
        }
    };
    let mut used = vec![false; own.len()];
    let mut part = |line: &str| {
        let line = without_end(line);
        if known.contains(line) && !takes_one(line, (0, line.len())) {
            return Part::Known;
        }
        let mine: Vec<usize> = (0..own.len()).filter(|i| own[*i].0 == line).collect();
        if let Some(i) = mine.iter().find(|i| !used[**i]) {
            used[*i] = true;
            return with_more(line, own[*i].1);
        }
        match mine.split_first() {
            Some((i, more))
                if more
                    .iter()
                    .all(|m| own[*m].1.source() == own[*i].1.source()) =>
            {
                with_more(line, own[*i].1)
            }
            _ => Part::New,
        }
    };
    text.split_inclusive(LINE_ENDS)
        .map(|line| (part(line), line))
        .collect()
}

pub fn new_lines<'t>(text: &'t str, held: &[Held], copy: &Template) -> Vec<&'t str> {
    let sorted = sorted(text, held, copy).into_iter();
    sorted
        .filter(|(part, _)| matches!(part, Part::New))
        .map(|(_, line)| line)
        .collect()
}

pub fn apart(text: &str, at: usize, length: usize) -> bool {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    !word(text[..at].chars().next_back()) && !word(text[at + length..].chars().next())
}

fn cut<'t>(pieces: Vec<Piece<'t>>, group: usize, value: &str) -> Vec<Piece<'t>> {
    let mut out = Vec::new();
    for piece in pieces {
        let Piece::Text(text) = piece else {
            out.push(piece);
            continue;
        };
        let mut from = 0;
        for (at, _) in text.match_indices(value) {
            out.push(Piece::Text(&text[from..at]));
            out.push(Piece::Place(group));
            from = at + value.len();
        }
        out.push(Piece::Text(&text[from..]));
    }
    out.retain(|p| !matches!(p, Piece::Text("")));
    out
}

fn inside_a_word(pieces: &[Piece]) -> Option<usize> {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    pieces.windows(2).find_map(|pair| match pair {
        [Piece::Text(t), Piece::Place(g)] if word(t.chars().next_back()) => Some(*g),
        [Piece::Place(g), Piece::Text(t)] if word(t.chars().next()) => Some(*g),
        _ => None,
    })
}

pub fn with_references(text: &str, held: &[Held], copy: &Template) -> Result<String, String> {
    if text.contains(OPEN) {
        return Err(format!(
            "the file on this Mac holds the text {MARK} itself, which stands for a reference only in the repository"
        ));
    }
    let groups = grouped(held);
    if let Some(g) = groups
        .iter()
        .find(|g| g.value.chars().count() < SHORTEST_VALUE)
    {
        return Err(format!(
            "the value of {} has fewer than {SHORTEST_VALUE} characters, so heimr cannot distinguish it from other text in the file",
            g.names()
        ));
    }
    let mut own: Vec<&Line> = Vec::new();
    let mut pieces: Vec<Piece> = Vec::new();
    for (part, line) in sorted(text, held, copy) {
        match part {
            Part::Known => pieces.push(Piece::Kept(line)),
            Part::New => pieces.push(Piece::Text(line)),
            Part::Own(reference_line) => {
                pieces.push(Piece::Own(own.len()));
                pieces.push(Piece::Kept(&line[without_end(line).len()..]));
                own.push(reference_line);
            }
            Part::More(known, texts) => {
                for (i, (from, to)) in texts.into_iter().enumerate() {
                    pieces.push(Piece::Text(&line[from..to]));
                    pieces.extend(known.references.get(i).map(Piece::Set));
                }
                pieces.push(Piece::Kept(&line[without_end(line).len()..]));
            }
        }
    }
    for (i, g) in groups.iter().enumerate() {
        pieces = cut(pieces, i, g.value);
    }
    if let Some(g) = inside_a_word(&pieces).filter(|_| !copy.joins_words()) {
        return Err(format!(
            "the value of {} is only a part of a longer word in the file",
            groups[g].names()
        ));
    }
    let stored = joined_again(&pieces, &groups, (&own, copy))?;
    let whole = Template::parse(&stored).map_err(|flaw| flaw.why)?;
    if !whole.matches(text.as_bytes()) {
        return Err("the references could not be put back into the file".into());
    }
    Ok(stored)
}

fn joined_again(
    pieces: &[Piece],
    groups: &[Group],
    (own, copy): (&[&Line], &Template),
) -> Result<String, String> {
    let set = pieces.iter().filter_map(|p| match p {
        Piece::Set(reference) => Some(*reference),
        _ => None,
    });
    let placed = own.iter().flat_map(|l| &l.references).chain(set);
    let placed: Vec<&Reference> = placed.collect();
    let copy = copy.references();
    let mut names = Vec::with_capacity(groups.len());
    for (i, group) in groups.iter().enumerate() {
        let here = |p: &&Piece| matches!(p, Piece::Place(g) if *g == i);
        let left = pieces.iter().filter(here).count();
        names.push(group.name_for((left, &placed), &copy)?);
    }
    let text = |piece: &Piece| match piece {
        Piece::Text(text) | Piece::Kept(text) => text.to_string(),
        Piece::Place(g) => placeholder(names[*g]),
        Piece::Set(reference) => placeholder(reference),
        Piece::Own(i) => own[*i].source(),
    };
    Ok(pieces.iter().map(text).collect())
}
