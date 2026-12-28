use crate::secrets::leftover::MASK;
use crate::secrets::lookup::is_looked_up;
use crate::secrets::template::SHORTEST_VALUE;

const FEWEST_CHANGES: usize = 5;
const LONGEST_RUN: usize = 5;
const PART_OF_A_TOKEN: &str = "!#$^";
const REFERENCES: [&str; 2] = ["op://", "keychain://"];

#[derive(PartialEq, Eq)]
enum Kind {
    Digit,
    Upper,
    Lower,
    Sign,
}

fn kind(c: char) -> Kind {
    match c {
        _ if c.is_numeric() => Kind::Digit,
        _ if c.is_uppercase() => Kind::Upper,
        _ if c.is_alphabetic() => Kind::Lower,
        _ => Kind::Sign,
    }
}

fn runs(part: &str) -> usize {
    let mut last = None;
    let mut count = 0;
    for now in part.chars().map(kind) {
        let capital = last == Some(Kind::Upper) && now == Kind::Lower;
        if last.as_ref() != Some(&now) && !capital {
            count += 1;
        }
        last = Some(now);
    }
    count
}

fn is_random(part: &str) -> bool {
    let (length, runs) = (part.chars().count(), runs(part));
    length >= SHORTEST_VALUE
        && part.contains(char::is_numeric)
        && part.contains(char::is_alphabetic)
        && runs >= FEWEST_CHANGES
        && length < runs * LONGEST_RUN
}

pub fn random_parts(text: &str) -> impl Iterator<Item = &str> {
    let quoted = |c: char| c.is_whitespace() || "\"'`".contains(c);
    let inside = |c: char| c.is_alphanumeric() || PART_OF_A_TOKEN.contains(c);
    text.split(quoted)
        .flat_map(|word| word.split(MASK))
        .filter(|word| !is_looked_up(word) && !REFERENCES.iter().any(|r| word.contains(r)))
        .flat_map(move |word| word.split(move |c| !inside(c)))
        .filter(|part| is_random(part))
}
