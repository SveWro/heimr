use crate::ctx::Ctx;
use crate::ui;

const MOST_LINES: usize = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Text {
    #[default]
    Refused,
    Asked,
    Allowed,
    Rehearsed,
}

impl Text {
    pub fn wanted((allow, yes): (bool, bool)) -> Text {
        match (allow, yes) {
            (true, _) => Text::Allowed,
            (false, true) => Text::Refused,
            (false, false) => Text::Asked,
        }
    }
}

fn set(ctx: &Ctx, text: Text) -> Text {
    let mut known = ctx.secrets.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut known.text, text)
}

pub fn while_text_is<T>(ctx: &Ctx, text: Text, run: impl FnOnce() -> T) -> T {
    let before = set(ctx, text);
    let done = run();
    set(ctx, before);
    done
}

pub fn mode(ctx: &Ctx) -> Text {
    ctx.secrets.lock().unwrap_or_else(|e| e.into_inner()).text
}

pub fn numbered(lines: &[usize]) -> String {
    let Some((last, first)) = lines.split_last() else {
        return String::new();
    };
    let first: Vec<String> = first.iter().map(usize::to_string).collect();
    match first.is_empty() {
        true => format!("line {last}"),
        false => format!("lines {} and {last}", first.join(", ")),
    }
}

pub fn doubt(lines: &[usize]) -> String {
    let named = &lines[..lines.len().min(MOST_LINES)];
    let is = if lines.len() == 1 { "is" } else { "are" };
    let more = match lines.len() - named.len() {
        0 => String::new(),
        more => format!(
            ", and so {}",
            match more {
                1 => "is 1 more line".to_string(),
                more => format!("are {more} more lines"),
            }
        ),
    };
    format!(
        "{} {is} new{more}, and heimr cannot determine whether a secret is in there",
        numbered(named)
    )
}

pub fn agreed(ctx: &Ctx, name: &str, (asked, text): (&[usize], &str)) -> Result<bool, String> {
    let lines: Vec<&str> = text.split('\n').collect();
    ui::note(&format!("{name}: {}", doubt(asked)));
    let width = asked.last().map_or(1, |n| n.to_string().len());
    for number in asked {
        let line = lines.get(number - 1).copied().unwrap_or_default();
        let line = line.strip_suffix('\r').unwrap_or(line);
        ui::own_text(&format!("  {number:>width$}  {line}"));
    }
    let question = match asked.len() {
        1 => "Store this line as it is? y yes, n no".to_string(),
        n if n > MOST_LINES => format!("Store all {n} lines as they are? y yes, n no"),
        _ => "Store these lines as they are? y yes, n no".to_string(),
    };
    let answer = ctx.sys.ask(&question, "no").map_err(|e| format!("{e:#}"))?;
    Ok(answer.is_some_and(|answer| ui::is_yes(&answer)))
}
