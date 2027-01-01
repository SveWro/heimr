use super::*;

pub fn diff(ctx: &Ctx, state: &mut State, area: Option<&str>, filter: Option<&str>) -> Result<i32> {
    let (rows, loose) = search(ctx, state, area, filter)?;
    remember_here(ctx, &rows, state);
    state.save(ctx.sys)?;
    if let Some(off) = named_area_off(ctx, area) {
        ui::done(Mark::Skip, &off);
        return Ok(0);
    }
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
    let mut unread = Unread::default();
    for r in rows.iter().filter(|r| r.status != Status::InSync) {
        if shown > 0 {
            ui::blank();
        }
        shown += 1;
        unread.alone += usize::from(for_a_reason(r));
        unread.all += usize::from(unreadable(r));
        show_difference(ctx, &doc, &all_areas, r)?;
    }
    if shown > 0 || unread_areas().is_empty() {
        diff_summary(shown, &unread);
    }
    Ok(left_unread(0))
}

#[derive(Default)]
struct Unread {
    all: usize,
    alone: usize,
}

impl Unread {
    fn word(&self) -> &'static str {
        match self.alone == 0 {
            true => "not readable",
            false => "left out",
        }
    }
}

fn unread_words(what: Option<Unreadable>) -> &'static str {
    match what {
        Some(Unreadable::File) => "  the file could not be read on this Mac; nothing was compared",
        Some(Unreadable::Repo) => {
            "  the file in the repository could not be read; nothing was compared"
        }
        Some(Unreadable::Unmerged) => {
            "  Git could not merge the file in the repository yet; nothing was compared"
        }
        Some(Unreadable::Link) => {
            "  the file in the repository lies behind a symbolic link; nothing was compared"
        }
        Some(Unreadable::List) => {
            "  the package tool gave no list on this Mac; nothing was compared"
        }
        Some(Unreadable::Setting) => {
            "  this Mac gave no value for the setting or does not have it; nothing was compared"
        }
        Some(Unreadable::Domain | Unreadable::LeftAlone) | None => {
            "  the domain could not be read on this Mac; nothing was compared"
        }
    }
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
    if r.entry.unreadable == Some(Unreadable::LeftAlone) {
        left_alone(&r.entry);
        return Ok(());
    }
    if unreadable(r) {
        ui::line(&o.dim(unread_words(r.entry.unreadable)));
        return Ok(());
    }
    let layer = all_areas
        .iter()
        .find(|a| a.kind() == r.entry.area())
        .filter(|_| r.entry.repo.is_some())
        .and_then(|a| a.destination(ctx, doc, &r.entry, None))
        .map(|l| match ctx.config.from_base(&ctx.machine, &r.entry.id) {
            true => Layer::Base,
            false => l,
        });
    if let Some(l) = layer {
        ui::line(&format!(
            "  {}  {} {}",
            o.dim("layer"),
            l.label(),
            o.dim(&ctx.scope(&l))
        ));
    }
    let veil = Veil::over(ctx);
    let shown = veil.row(r);
    match (&shown.entry.repo, &shown.entry.mac, &r.entry.id) {
        (Some(Val::Hash(_)), _, EntryId::File(rel)) => file_diff(ctx, rel)?,
        (Some(Val::List(re)), Some(Val::List(m)), _) => {
            let differs = |i: usize| match (&r.entry.repo, &r.entry.mac) {
                (Some(Val::List(a)), Some(Val::List(b))) => a.get(i) != b.get(i),
                _ => true,
            };
            list_diff(re, m, &differs)
        }
        (_, _, EntryId::Service(..) | EntryId::DefaultApp(_)) => service_diff(&r.entry),
        (repo, mac, _) => {
            value_diff(repo, mac);
            let lines = |e: &Entry| inner_differences(&e.repo, &e.mac).len();
            if lines(&shown.entry) < lines(&r.entry) {
                ui::line("    a value that is not shown differs too");
            }
        }
    }
    if let Some(n) = login_note(&r.entry) {
        ui::line(&format!("  {n}"));
    }
    Ok(())
}

fn service_diff(e: &Entry) {
    let o = ui::out();
    ui::line(&format!("  {}  {}", o.repo(), super::shown(e, &e.repo)));
    ui::line(&format!("  {}   {}", o.mac(), super::shown(e, &e.mac)));
    if let Some(note) = &e.note {
        ui::line(&format!("  {}", o.dim(&ui::sanitize(note))));
    }
}

fn left_alone(e: &Entry) {
    let why = ui::sanitize(e.note.as_deref().unwrap_or_default());
    ui::line(&ui::out().dim(&format!("  left unchanged: {why}")));
}

fn file_diff(ctx: &Ctx, rel: &str) -> Result<()> {
    let repo_file = crate::copies::deciding(ctx, rel)
        .map(|c| c.path)
        .unwrap_or_else(|| ctx.repo.join(&ctx.desired.files_dir).join(rel));
    let mac_file = ctx.home.join(rel);
    if crate::secrets::holds(ctx, rel) {
        return private_diff(ctx, rel, (&repo_file, &mac_file));
    }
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
        let sides = side_names(ctx, &repo_file, &mac_file);
        let veil = Veil::over(ctx);
        let mut in_header = true;
        for l in text.lines() {
            in_header = in_header && !l.starts_with("@@");
            let shown = if in_header {
                header_line(l, &sides)
            } else {
                diff_line(&veil.line(l))
            };
            ui::line(&format!("  {shown}"));
        }
        let side = |mark: char| -> String {
            let lines = text.lines().filter(|l| l.starts_with(mark));
            lines.map(|l| format!("{}\n", &l[1..])).collect()
        };
        if let Some(n) = crate::agent::login_note(&side('-'), &side('+')) {
            ui::line(&format!("  {n}"));
        }
    } else if mode_line.is_none() {
        ui::line(&ui::out().dim("  no line diff; the file is missing on one side"));
    }
    if let Some(m) = mode_line {
        ui::line(&m);
    }
    Ok(())
}

fn side_names(ctx: &Ctx, repo_file: &Path, mac_file: &Path) -> (String, String) {
    let repo = repo_file
        .strip_prefix(&ctx.repo)
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| ui::tilde(&ctx.home, repo_file));
    (repo, ui::tilde(&ctx.home, mac_file))
}

fn private_diff(ctx: &Ctx, rel: &str, (repo_file, mac_file): (&Path, &Path)) -> Result<()> {
    use crate::secrets::compare::{differences, Difference};
    let o = ui::out();
    let mode_line = mode_difference(ctx, rel, repo_file, mac_file);
    match (ctx.sys.read(repo_file)?, ctx.sys.read(mac_file)?) {
        (Some(repo), Some(mac)) => match differences(&repo, &mac) {
            Difference::Lines(lines) => {
                let sides = side_names(ctx, repo_file, mac_file);
                for l in ["---", "+++"] {
                    ui::line(&format!("  {}", header_line(l, &sides)));
                }
                let veil = Veil::over(ctx);
                for l in &lines {
                    ui::line(&format!("  {}", diff_line(&veil.line(l))));
                }
            }
            Difference::TooLarge => {
                ui::line(&o.dim("  no line diff; the file is larger than 1 MiB"));
            }
            Difference::Same if repo == mac => ui::line(&o.dim(
                "  the file on this Mac holds the references themselves instead of the values",
            )),
            Difference::Same if crate::secrets::edited_beside(ctx, rel, (&repo, &mac)) => {
                ui::line(&o.dim(
                    "  a line with a reference has more text on this Mac, not shown because a secret could be in there",
                ))
            }
            Difference::Same if mode_line.is_none() => ui::line(&o.dim(
                "  the text around the references is the same; the repository names another reference since heimr wrote the file",
            )),
            Difference::Same => {}
        },
        _ => ui::line(&o.dim("  no line diff; the file is missing on one side")),
    }
    if let Some(m) = mode_line {
        ui::line(&m);
    }
    Ok(())
}

fn wanted_mode(ctx: &Ctx, rel: &str) -> Option<String> {
    let want = ctx.desired.files_mode.get(rel)?;
    match areas::files::parse_mode(want) {
        Some(m) if crate::secrets::listed(ctx, rel) => {
            Some(format!("{:o}", crate::secrets::private_mode(Some(m))))
        }
        _ => Some(want.clone()),
    }
}

fn mode_difference(ctx: &Ctx, rel: &str, repo_file: &Path, mac_file: &Path) -> Option<String> {
    match (wanted_mode(ctx, rel), ctx.sys.mode_of(mac_file)) {
        (Some(want), Some(actual)) if areas::files::parse_mode(&want) != Some(actual) => Some(
            format!("  mode: the repo expects {want}, the file has {actual:o}"),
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

fn header_line(l: &str, (repo, mac): &(String, String)) -> String {
    let o = ui::out();
    if l.starts_with("---") {
        format!("{}  {}", o.repo(), o.dim(repo))
    } else if l.starts_with("+++") {
        format!("{}   {}", o.mac(), o.dim(mac))
    } else {
        o.dim(l)
    }
}

fn diff_line(l: &str) -> String {
    let o = ui::out();
    if l.starts_with("@@") || l.starts_with('\\') {
        o.dim(l)
    } else if let Some(rest) = l.strip_prefix('+') {
        format!("{}   {rest}", o.mac())
    } else if let Some(rest) = l.strip_prefix('-') {
        format!("{}  {rest}", o.repo())
    } else {
        format!("      {}", l.strip_prefix(' ').unwrap_or(l))
    }
}

fn list_diff(repo: &[String], mac: &[String], differs: &dyn Fn(usize) -> bool) {
    let o = ui::out();
    let rows = repo.len().max(mac.len());
    for i in 0..rows {
        let a = repo.get(i).map(String::as_str);
        let b = mac.get(i).map(String::as_str);
        if !differs(i) {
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
    for line in inner_differences(repo, mac) {
        ui::line(&format!("    {line}"));
    }
}

fn inner_differences(repo: &Option<Val>, mac: &Option<Val>) -> Vec<String> {
    match (repo, mac) {
        (Some(Val::Plist(a)), Some(Val::Plist(b))) => plistutil::differences(a, b, 20),
        _ => Vec::new(),
    }
}

fn diff_summary(shown: usize, unread: &Unread) {
    let differing = shown - unread.all;
    if shown == 0 {
        ui::done(Mark::Ok, "No differences.");
    } else if differing == 0 {
        ui::done(
            Mark::Warn,
            &format!(
                "{} {}, nothing compared.",
                n(unread.all, "entry", "entries"),
                unread.word()
            ),
        );
    } else {
        let mut text = format!(
            "{} {}",
            n(differing, "entry", "entries"),
            if differing == 1 { "differs" } else { "differ" }
        );
        if unread.all > 0 {
            text.push_str(&format!("; {} {}", unread.all, unread.word()));
        }
        ui::done(Mark::Step, &format!("{text}."));
    }
}
