use crate::secrets::random::random_parts;

const LONGEST_COMMAND: usize = 4096;
const ENVIRONMENT: [&str; 2] = ["env:", "env."];

pub fn unquoted(value: &str) -> &str {
    let value = value.trim();
    let inside = |quote: char| value.strip_prefix(quote)?.strip_suffix(quote);
    inside('"').or_else(|| inside('\'')).unwrap_or(value)
}

fn end_of_command(text: &str) -> Option<usize> {
    let mut open = 1;
    let mut signs = text.char_indices().take(LONGEST_COMMAND);
    let end = signs.find(|(_, c)| {
        match c {
            '(' => open += 1,
            ')' => open -= 1,
            _ => {}
        }
        open == 0
    });
    end.map(|(at, _)| at)
}

pub fn command_in(value: &str) -> Option<&str> {
    let command = unquoted(value).strip_prefix("$(")?;
    let end = end_of_command(command)?;
    (end + 1 == command.len()).then(|| &command[..end])
}

fn is_a_name(name: &str, letter: impl Fn(char) -> bool) -> bool {
    let of = |c: char| c == '_' || letter(c);
    name.starts_with(of) && name.chars().all(|c| of(c) || c.is_ascii_digit())
}

pub fn is_looked_up(value: &str) -> bool {
    let Some(name) = unquoted(value).strip_prefix('$') else {
        return false;
    };
    if name.starts_with('(') {
        return command_in(value).is_some();
    }
    let braces = name.strip_prefix('{').and_then(|n| n.strip_suffix('}'));
    let own = braces.unwrap_or(name);
    let argument = own.len() == 1 && own.starts_with(|c: char| c.is_ascii_digit());
    argument
        || match braces {
            Some(name) => {
                let own = ENVIRONMENT.iter().find_map(|p| name.strip_prefix(p));
                is_a_name(own.unwrap_or(name), |c| c.is_ascii_alphabetic())
            }
            None => is_a_name(name, |c| c.is_ascii_uppercase()),
        }
}

pub fn is_an_edit(value: &str) -> bool {
    let value = value.replace('\\', "");
    let value = unquoted(&value);
    let around = |open: &str, close: char| {
        value.len() > open.len() && value.starts_with(open) && value.ends_with(close)
    };
    let name = value.strip_prefix('$').unwrap_or_default();
    is_looked_up(value)
        || around("${", '}')
        || around("(", ')')
        || around("`", '`')
        || random_parts(name).next().is_none()
            && is_a_name(name.split('[').next().unwrap_or(name), |c| {
                c.is_ascii_alphabetic()
            })
}
