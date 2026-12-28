const WORDS: [&str; 38] = [
    "access",
    "add",
    "api",
    "auth",
    "change",
    "changed",
    "disabled",
    "dummy",
    "enter",
    "example",
    "fill",
    "goes",
    "here",
    "hidden",
    "in",
    "insert",
    "it",
    "key",
    "me",
    "my",
    "password",
    "paste",
    "personal",
    "placeholder",
    "put",
    "redacted",
    "removed",
    "replace",
    "sample",
    "secret",
    "the",
    "this",
    "todo",
    "token",
    "undefined",
    "value",
    "with",
    "your",
];

const TELLING: [&str; 11] = [
    "changeme",
    "dummy",
    "example",
    "insert",
    "paste",
    "placeholder",
    "redacted",
    "replace",
    "sample",
    "todo",
    "your",
];

pub fn is_filler(text: &str) -> bool {
    let sign = |c: char| c.is_whitespace() || "-_.<>[]{}*".contains(c);
    let text = text.to_lowercase();
    let parts: Vec<&str> = text.split(sign).filter(|part| !part.is_empty()).collect();
    let other = |part: &&str| !is_one_character(part) && !is_made_of_words(part);
    let others = parts.iter().copied().filter(other).count();
    if is_one_character(&text) || others == 0 {
        return true;
    }
    let tag = text.starts_with('<') && text.ends_with('>');
    let told = parts.iter().any(|part| TELLING.contains(part));
    let named = others == 1 && !parts.last().is_some_and(other);
    (tag || told && named) && !text.contains(char::is_numeric)
}

fn is_one_character(text: &str) -> bool {
    let mut chars = text.chars();
    let first = chars.next();
    chars.all(|c| Some(c) == first)
}

fn is_made_of_words(text: &str) -> bool {
    let mut ends = vec![false; text.len() + 1];
    ends[0] = true;
    for at in 0..text.len() {
        if !ends[at] {
            continue;
        }
        let Some(rest) = text.get(at..) else {
            continue;
        };
        for word in WORDS.iter().filter(|word| rest.starts_with(**word)) {
            ends[at + word.len()] = true;
        }
    }
    ends[text.len()]
}
