use super::*;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Format {
    Markdown,
    Csv,
}

const HEADERS: [&str; 9] = [
    "Mac",
    "heimr",
    "Last report",
    "macOS",
    "To apply",
    "New",
    "Conflicts",
    "Updates",
    "Last error",
];

type Line = [String; 9];

fn number(k: usize) -> String {
    k.to_string()
}

fn unread_error(unread: &[String]) -> Option<String> {
    (!unread.is_empty()).then(|| format!("could not read {}", agent::listing(unread)))
}

fn here_line(ctx: &Ctx, rows: &[Row]) -> Line {
    let c = counted(rows);
    [
        ctx.machine.clone(),
        env!("CARGO_PKG_VERSION").into(),
        agent::local_time(agent::now()),
        agent::macos_version(ctx).unwrap_or_default(),
        number(c.apply),
        number(c.new),
        number(c.conflict),
        commands::updates_waiting(ctx, rows).map_or_else(String::new, number),
        unread_error(&agent::unread_names(rows)).unwrap_or_default(),
    ]
}

fn unfinished(r: &Report) -> Option<String> {
    let a = r.answer.as_ref().filter(|a| a.outcome != "done")?;
    let why = a.reason.as_deref().unwrap_or("no reason given");
    Some(format!("{} {}: {why}", a.command, a.outcome))
}

fn last_error(m: &str, r: &Report, now: u64) -> String {
    let found = match machine_readable::state_of(r, now) {
        ("off", _) => Some("remote control is off".to_string()),
        ("stale", _) => Some("no new report for too long".to_string()),
        (_, Some(why)) => Some(why),
        _ => held_back_note(m, r)
            .or_else(|| unread_error(&r.unread))
            .or_else(|| unfinished(r)),
    };
    found.unwrap_or_default()
}

fn line_of(m: &str, seen: Option<&Seen>, now: u64) -> Line {
    let mut line = Line::default();
    line[0] = m.to_string();
    let r = match seen {
        Some(Seen::Trusted(r)) => r,
        Some(Seen::Untrusted(why)) => {
            line[8] = ui::as_typed(why, "heimr fleet");
            return line;
        }
        Some(Seen::Renamed(why)) => {
            line[8] = why.clone();
            return line;
        }
        _ => {
            line[8] = "no report".into();
            return line;
        }
    };
    line[1].clone_from(&r.version);
    line[2] = agent::local_time(r.at);
    line[3] = r.macos.clone().unwrap_or_default();
    if r.ok && !remote::stopped(r) {
        line[4] = number(r.to_apply);
        line[5] = number(r.new);
        line[6] = number(r.conflicts);
        line[7] = r.updates.map_or_else(String::new, number);
    }
    line[8] = last_error(m, r, now);
    line
}

fn one_line(text: &str) -> String {
    ui::sanitize(&text.split_whitespace().collect::<Vec<_>>().join(" "))
}

pub fn markdown_cell(text: &str) -> String {
    let mut out = String::new();
    for c in one_line(text).chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '@' => out.push_str("&#64;"),
            '\\' | '|' | '`' | '*' | '_' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out
}

fn formula(rest: &str) -> bool {
    rest.trim_start()
        .starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠'])
}

pub fn csv_cell(text: &str) -> String {
    let mut out = String::new();
    for (i, part) in one_line(text).split(';').enumerate() {
        if i > 0 {
            out.push(';');
        }
        if formula(part) {
            out.push('\'');
        }
        out.push_str(part);
    }
    if out.contains([',', '"', ';', '\'']) {
        out = format!("\"{}\"", out.replace('"', "\"\""));
    }
    out
}

fn markdown(lines: &[Line]) -> String {
    let row = |cells: Vec<String>| format!("| {} |", cells.join(" | "));
    let mut out = vec![row(HEADERS.map(String::from).to_vec())];
    let rule = |i: usize| if (4..8).contains(&i) { "---:" } else { "---" };
    out.push(row((0..HEADERS.len()).map(|i| rule(i).into()).collect()));
    let cells = |line: &Line| row(line.iter().map(|c| markdown_cell(c)).collect());
    out.extend(lines.iter().map(cells));
    out.join("\n")
}

fn csv(lines: &[Line]) -> String {
    let mut out = vec![HEADERS.join(",")];
    let row = |line: &Line| {
        let cells: Vec<String> = line.iter().map(|c| csv_cell(c)).collect();
        cells.join(",")
    };
    out.extend(lines.iter().map(row));
    out.join("\n")
}

pub fn report(ctx: &Ctx, state: &mut State, only: Option<&str>, format: Format) -> Result<i32> {
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let machines = others(ctx, only);
    let look = if machines.is_empty() {
        remote::Look::default()
    } else {
        remote::reports(ctx, &machines)?
    };
    let mut lines = Vec::new();
    if here_wanted(ctx, only) {
        let rows = local_rows(ctx, state)?;
        state.save(ctx.sys)?;
        lines.push(here_line(ctx, &rows));
    }
    let now = agent::now();
    lines.extend(machines.iter().map(|m| line_of(m, look.seen.get(m), now)));
    ui::json(&match format {
        Format::Markdown => markdown(&lines),
        Format::Csv => csv(&lines),
    });
    Ok(0)
}
