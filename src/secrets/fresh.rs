use crate::secrets::lookup::{command_in, is_looked_up, unquoted};
use crate::secrets::template::{Line, Reference};
use std::collections::HashSet;

const READS: &str = "op read ";
const BARE: [&str; 2] = ["--no-newline ", "-n "];

fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
}

fn only_reads(command: &str) -> bool {
    let Some(name) = command.strip_prefix(READS) else {
        return false;
    };
    let name = BARE.iter().find_map(|o| name.strip_prefix(o));
    let name = name.unwrap_or(&command[READS.len()..]).trim();
    let bare = unquoted(name);
    (bare != name || !name.contains(' ')) && Reference::parse(bare).is_ok()
}

fn holds_no_text(value: &str) -> bool {
    let only_references = Line::parse(value).is_ok_and(|l| l.filled(|_| "").is_empty());
    let looked_up = || match command_in(value) {
        Some(command) => only_reads(command),
        None => is_looked_up(value),
    };
    only_references || looked_up()
}

fn names_references(text: &str) -> impl Iterator<Item = (&str, Line)> {
    let parsed = lines(text).filter_map(|line| Some((line, Line::parse(line).ok()?)));
    parsed.filter(|(_, line)| !line.is_plain())
}

pub struct Texts<'t> {
    pub copy: &'t str,
    pub also_known: &'t str,
    pub stored: &'t str,
}

pub fn lines_to_ask_about(texts: &Texts, free: &[String]) -> Vec<usize> {
    let (copy, stored) = (texts.copy, texts.stored);
    let known: HashSet<&str> = lines(copy).chain(lines(texts.also_known)).collect();
    let there: HashSet<&str> = lines(stored).collect();
    let patterns: Vec<(&str, Line)> = names_references(copy).collect();
    let is_free = |r: &Reference| free.iter().any(|f| f == r.text());
    let all_free = |line: &Line| line.references().iter().all(is_free);
    let mut own = patterns.iter().map(|(_, line)| line);
    let mut kept = names_references(stored);
    if !patterns.is_empty() && own.all(all_free) && kept.all(|(_, line)| all_free(&line)) {
        return Vec::new();
    }
    let has_text = |line: &Line| !line.filled(|_| "").trim().is_empty();
    let gone = patterns
        .iter()
        .map(|(l, p)| !there.contains(l) && has_text(p));
    let mut left: Vec<bool> = gone.collect();
    let mut fits = |line: &str| {
        let filled = |pattern: &Line, free: bool| {
            let places = pattern.values(line).unwrap_or_default();
            let mut fine = places
                .iter()
                .map(|(r, text)| free && is_free(r) || holds_no_text(text));
            !places.is_empty() && fine.all(|fine| fine)
        };
        let changed = (0..patterns.len()).find(|i| left[*i] && filled(&patterns[*i].1, true));
        if let Some(i) = changed {
            left[i] = false;
        }
        changed.is_some() || patterns.iter().any(|(_, pattern)| filled(pattern, false))
    };
    let numbered = lines(stored).enumerate();
    numbered
        .filter(|(_, line)| !line.trim().is_empty() && !known.contains(line) && !fits(line))
        .map(|(i, _)| i + 1)
        .collect()
}
