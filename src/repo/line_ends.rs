use super::{fed, git, literals, names, Ctx, BASE_FILE, CONFIG_FILE};
use crate::ui;

const AT_ONCE: usize = 100;

fn converted(entry: &str) -> Option<String> {
    let (about, path) = entry.split_once('\t')?;
    let about: Vec<&str> = about.split_whitespace().collect();
    let there = *about.get(1)?;
    let differs = about.first()?.strip_prefix("i/") != there.strip_prefix("w/");
    let returns = there == "w/crlf" && about.contains(&"eol=crlf");
    let lost = matches!(there, "w/crlf" | "w/mixed") && differs && !returns;
    lost.then(|| path.to_string())
}

fn filtered(ctx: &Ctx, paths: &[String]) -> Vec<String> {
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    let told = fed(ctx, &["check-attr", "-z", "--stdin", "filter"], &paths);
    let told = told.map(|o| names(&o)).unwrap_or_default();
    let (told, _) = told.as_chunks::<3>();
    let set = |set: &str| !["unspecified", "unset"].contains(&set);
    let set = told.iter().filter(|[_, _, to]| set(to));
    set.map(|[path, _, _]| path.clone()).collect()
}

pub(super) fn tell_converted(ctx: &Ctx, staged: &[String]) {
    let mut files = staged.to_vec();
    files.retain(|path| path != CONFIG_FILE && path != BASE_FILE);
    let mut found = Vec::new();
    for some in files.chunks(AT_ONCE) {
        let asked = literals(some);
        let mut args = vec!["ls-files", "--eol", "-z", "--"];
        args.extend(asked.iter().map(String::as_str));
        if let Ok(told) = git(ctx, &args) {
            found.extend(names(&told).iter().filter_map(|e| converted(e)));
        }
    }
    if found.is_empty() {
        return;
    }
    let filtered = filtered(ctx, &found);
    found.retain(|path| !filtered.contains(path));
    if !found.is_empty() {
        ui::warn(&format!(
            "Git changed the line endings from CRLF to LF in what it commits of {}, so the other Macs get LF and the copy here keeps CRLF; core.autocrlf or a .gitattributes file asks Git for that",
            crate::agent::listing(&found)
        ));
    }
}
