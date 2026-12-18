use super::*;

pub fn diff(ctx: &Ctx, state: &mut State, area: Option<&str>, filter: Option<&str>) -> Result<i32> {
    let (rows, loose) = search(ctx, state, area, filter)?;
    remember_in_sync(&rows, state);
    state.save(ctx.sys)?;
    if let Some(f) = filter {
        if rows.is_empty() {
            ui::done(
                Mark::Skip,
                &format!("Nothing matches {f:?} on {}.", ctx.machine),
            );
            return Ok(left_unread(0));
        }
        if loose {
            ui::note(&format!(
                "No entry is named {f:?}; showing the entries that contain it"
            ));
            ui::blank();
        }
    }
    let doc = ctx.load_doc()?;
    let all_areas = areas::all();
    let mut shown = 0;
    let mut unread = 0;
    for r in rows.iter().filter(|r| r.status != Status::InSync) {
        if shown > 0 {
            ui::blank();
        }
        shown += 1;
        if unreadable(r) {
            unread += 1;
        }
        show_difference(ctx, &doc, &all_areas, r)?;
    }
    if shown > 0 || unread_areas().is_empty() {
        diff_summary(shown, unread);
    }
    Ok(left_unread(0))
}

fn show_difference(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    all_areas: &[Box<dyn Area>],
    r: &Row,
) -> Result<()> {
    ui::line(&format!(
        "{} {}  {}",
        r.entry.area(),
        ui::sanitize(&r.entry.label),
        status_word(r)
    ));
    let o = ui::out();
    if unreadable(r) {
        ui::line(&o.dim(match r.entry.unreadable {
            Some(Unreadable::File) => {
                "  the file could not be read on this Mac; nothing was compared"
            }
            Some(Unreadable::List) => {
                "  the package tool gave no list on this Mac; nothing was compared"
            }
            Some(Unreadable::Setting) => {
                "  this Mac gave no value for the setting or does not have it; nothing was compared"
            }
            Some(Unreadable::Domain) | None => {
                "  the domain could not be read on this Mac; nothing was compared"
            }
        }));
        return Ok(());
    }
    let layer = all_areas
        .iter()
        .find(|a| a.kind() == r.entry.area())
        .filter(|_| r.entry.repo.is_some())
        .and_then(|a| a.destination(ctx, doc, &r.entry, None));
    if let Some(l) = layer {
        ui::line(&format!(
            "  {}  {} {}",
            o.dim("layer"),
            l.label(),
            o.dim(&ctx.scope(&l))
        ));
    }
    match (&r.entry.repo, &r.entry.mac, &r.entry.id) {
        (Some(Val::Hash(_)), _, EntryId::File(rel)) => file_diff(ctx, rel)?,
        (Some(Val::List(re)), Some(Val::List(m)), _) => list_diff(re, m),
        (repo, mac, _) => value_diff(repo, mac),
    }
    Ok(())
}

fn file_diff(ctx: &Ctx, rel: &str) -> Result<()> {
    let repo_file = crate::copies::deciding(ctx, rel)
        .map(|c| c.path)
        .unwrap_or_else(|| ctx.repo.join(&ctx.desired.files_dir).join(rel));
    let mac_file = ctx.home.join(rel);
    let out = ctx.sys.run(
        "diff",
        &[
            "-u",
            "-L",
            "repo",
            "-L",
            "mac",
            &repo_file.to_string_lossy(),
            &mac_file.to_string_lossy(),
        ],
    )?;
    let text = out.stdout_str();
    let mode_line = mode_difference(ctx, rel, &repo_file, &mac_file);
    if !text.trim().is_empty() {
        let sides = (
            repo_file
                .strip_prefix(&ctx.repo)
                .map(|p| p.display().to_string())
                .unwrap_or_else(|_| ui::tilde(&ctx.home, &repo_file)),
            ui::tilde(&ctx.home, &mac_file),
        );
        for l in text.lines() {
            ui::line(&format!("  {}", diff_line(l, &sides)));
        }
    } else if mode_line.is_none() {
        ui::line(&ui::out().dim("  no line diff; the file is missing on one side"));
    }
    if let Some(m) = mode_line {
        ui::line(&m);
    }
    Ok(())
}

fn mode_difference(ctx: &Ctx, rel: &str, repo_file: &Path, mac_file: &Path) -> Option<String> {
    match (ctx.desired.files_mode.get(rel), ctx.sys.mode_of(mac_file)) {
        (Some(want), Some(actual)) if areas::files::parse_mode(want) != Some(actual) => Some(
            format!("  mode: the repo wants {want}, the file has {actual:o}"),
        ),
        (None, Some(actual))
            if actual & 0o111 == 0
                && ctx.sys.mode_of(repo_file).is_some_and(|m| m & 0o111 != 0) =>
        {
            Some("  mode: the repo copy is executable, the file on this Mac is not".to_string())
        }
        (None, Some(actual))
            if actual & 0o111 != 0
                && ctx.sys.mode_of(repo_file).is_some_and(|m| m & 0o111 == 0) =>
        {
            Some("  mode: the file on this Mac is executable, the repo copy is not".to_string())
        }
        _ => None,
    }
}

fn diff_line(l: &str, (repo, mac): &(String, String)) -> String {
    let o = ui::out();
    if l.starts_with("---") {
        format!("{}  {}", o.repo(), o.dim(repo))
    } else if l.starts_with("+++") {
        format!("{}   {}", o.mac(), o.dim(mac))
    } else if l.starts_with("@@") || l.starts_with('\\') {
        o.dim(l)
    } else if let Some(rest) = l.strip_prefix('+') {
        format!("{}   {rest}", o.mac())
    } else if let Some(rest) = l.strip_prefix('-') {
        format!("{}  {rest}", o.repo())
    } else {
        format!("      {}", l.strip_prefix(' ').unwrap_or(l))
    }
}

fn list_diff(repo: &[String], mac: &[String]) {
    let o = ui::out();
    let rows = repo.len().max(mac.len());
    for i in 0..rows {
        let a = repo.get(i).map(String::as_str);
        let b = mac.get(i).map(String::as_str);
        if a == b {
            ui::line(&format!("  {:>2}        {}", i + 1, a.unwrap_or("")));
            continue;
        }
        let mut number = format!("{:>2}", i + 1);
        if let Some(a) = a {
            ui::line(&format!("  {number}  {}  {a}", o.repo()));
            number = "  ".to_string();
        }
        if let Some(b) = b {
            ui::line(&format!("  {number}  {}   {b}", o.mac()));
        }
    }
}

fn value_diff(repo: &Option<Val>, mac: &Option<Val>) {
    let o = ui::out();
    let full = |v: &Option<Val>| match v {
        Some(Val::Plist(p)) => {
            format!("{} ({})", plistutil::short(p), plistutil::type_name(p))
        }
        other => short_opt(other),
    };
    ui::line(&format!("  {}  {}", o.repo(), full(repo)));
    ui::line(&format!("  {}   {}", o.mac(), full(mac)));
    if let (Some(Val::Plist(a)), Some(Val::Plist(b))) = (repo, mac) {
        for line in plistutil::differences(a, b, 20) {
            ui::line(&format!("    {line}"));
        }
    }
}

fn diff_summary(shown: usize, unread: usize) {
    let differing = shown - unread;
    if shown == 0 {
        ui::done(Mark::Ok, "No differences.");
    } else if differing == 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} not readable, nothing compared.",
                n(unread, "entry", "entries")
            ),
        );
    } else {
        let mut text = format!(
            "{} {}",
            n(differing, "entry", "entries"),
            if differing == 1 { "differs" } else { "differ" }
        );
        if unread > 0 {
            text.push_str(&format!("; {unread} not readable"));
        }
        ui::done(Mark::Step, &format!("{text}."));
    }
}
