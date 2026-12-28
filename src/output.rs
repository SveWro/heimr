pub fn n(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

pub fn quoted_names<T: AsRef<str>>(names: &[T]) -> String {
    let quoted: Vec<String> = names.iter().map(|n| shell_quote(n.as_ref())).collect();
    let quoted = quoted.join(" ");
    match names.iter().any(|n| n.as_ref().starts_with('-')) {
        true => format!("-- {quoted}"),
        false => quoted,
    }
}

pub fn named_command<T: AsRef<str>>(command: &str, names: &[T], options: &str) -> String {
    let quoted = quoted_names(names);
    match quoted.starts_with("-- ") {
        true => format!("{command}{options} {quoted}"),
        false => format!("{command} {quoted}{options}"),
    }
}

pub fn with_yes(command: &str) -> String {
    let mut quoted = false;
    let mut chars = command.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if !quoted => drop(chars.next()),
            '\'' => quoted = !quoted,
            ' ' if !quoted && command[at..].starts_with(" -- ") => {
                return format!("{} --yes{}", &command[..at], &command[at..]);
            }
            _ => {}
        }
    }
    format!("{command} --yes")
}

pub fn shell_quote(s: &str) -> String {
    if !s.is_empty()
        && !s.starts_with('~')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:@=+,~".contains(c))
    {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}
