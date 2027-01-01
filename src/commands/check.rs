use super::*;
use crate::base::BASE_FILE;

const LAYER_KEYS: [&str; 19] = [
    "packages",
    "services",
    "default_apps",
    "defaults",
    "defaults_host",
    "defaults_reset",
    "defaults_host_reset",
    "defaults_whole",
    "apps",
    "appearance",
    "headless",
    "system",
    "menubar",
    "dock",
    "wallpaper",
    "terminal",
    "sudo",
    "files",
    "manage",
];

fn unknown_keys(table: &dyn toml_edit::TableLike, known: &[&str], at: &str, out: &mut Vec<String>) {
    for (k, _) in table.iter() {
        if !known.contains(&k) {
            out.push(format!(
                "{at}{k}: unknown key (maybe a typo, or it belongs in another section)"
            ));
        }
    }
}

const FILES_KEYS: [&str; 5] = ["dir", "early", "mode", "not_secret", "secrets"];

const PLAIN_KEYS: [(&str, &[&str]); 6] = [
    ("services", &["brew", "agents"]),
    ("menubar", &["hide_extras", "show_extras"]),
    ("dock", &["left", "right"]),
    ("terminal", &["plist"]),
    ("sudo", &["touch_id"]),
    ("wallpaper", &["source", "url", "sha256", "path", "title"]),
];

fn layer_keys(table: &dyn toml_edit::TableLike, at: &str, out: &mut Vec<String>) {
    let sub = |name: &str| table.get(name).and_then(toml_edit::Item::as_table_like);
    if let Some(t) = sub("packages") {
        let mut keys: Vec<&str> = crate::areas::packages::PackageKind::ALL
            .iter()
            .map(|k| k.list_key())
            .collect();
        keys.push("ignore");
        unknown_keys(t, &keys, &format!("{at}packages."), out);
    }
    if let Some(t) = sub("files") {
        unknown_keys(t, &FILES_KEYS, &format!("{at}files."), out);
    }
    if let Some(t) = sub("manage") {
        let known = AreaKind::ALL.map(AreaKind::name);
        for (k, _) in t.iter() {
            if !known.contains(&k) {
                out.push(format!(
                    "{at}manage.{k}: not an area, so the line switches nothing off; areas are {}",
                    areas::names(&AreaKind::ALL)
                ));
            }
        }
    }
    for (name, keys) in PLAIN_KEYS {
        if let Some(t) = sub(name) {
            unknown_keys(t, keys, &format!("{at}{name}."), out);
        }
    }
    if let Some(t) = sub("apps") {
        for (name, item) in t.iter() {
            if let Some(a) = item.as_table_like() {
                unknown_keys(
                    a,
                    &["domain", "process", "launch", "values"],
                    &format!("{at}apps.{name}."),
                    out,
                );
            }
        }
    }
}

const SECTION_KEYS: [(&str, &[&str]); 4] = [
    ("tap", &["name", "url"]),
    ("heimr", &["requires"]),
    (
        "settings",
        &[
            "noise",
            "wallpaper_dir",
            "wallpaper_max_repo_size",
            "catalog",
            "account",
            "advice",
        ],
    ),
    (
        "automation",
        &[
            "auto_apply",
            "notify",
            "require_signed",
            "interval",
            "remote",
        ],
    ),
];

pub fn unknown_config_keys(doc: &toml_edit::DocumentMut) -> Vec<String> {
    let mut out = Vec::new();
    let root = doc.as_table();
    let mut top: Vec<&str> = vec![
        "tap",
        "machine",
        "profile",
        "settings",
        "automation",
        "capture",
        "heimr",
    ];
    top.extend(LAYER_KEYS);
    unknown_keys(root, &top, "", &mut out);
    layer_keys(root, "", &mut out);
    let sub = |name: &str| root.get(name).and_then(toml_edit::Item::as_table_like);
    for (section, known) in SECTION_KEYS {
        if let Some(t) = sub(section) {
            unknown_keys(t, known, &format!("{section}."), &mut out);
        }
    }
    if let Some(t) = sub("capture") {
        let mut known: Vec<&str> = vec!["default"];
        known.extend(AreaKind::ALL.map(AreaKind::name));
        unknown_keys(t, &known, "capture.", &mut out);
    }
    named_layer_keys(root, &mut out);
    out
}

fn named_layer_keys(root: &toml_edit::Table, out: &mut Vec<String>) {
    for (group, extra) in [
        ("machine", &["profiles", "ssh", "control"][..]),
        ("profile", &["ssh"][..]),
    ] {
        let Some(t) = root.get(group).and_then(toml_edit::Item::as_table_like) else {
            continue;
        };
        for (name, item) in t.iter() {
            let Some(layer) = item.as_table_like() else {
                out.push(format!("{group}.{name}: must be a table"));
                continue;
            };
            let mut known: Vec<&str> = extra.to_vec();
            known.extend(LAYER_KEYS);
            let at = format!("{group}.{name}.");
            unknown_keys(layer, &known, &at, out);
            layer_keys(layer, &at, out);
        }
    }
}

pub fn problems(ctx: &Ctx) -> Result<Vec<String>> {
    let cfg = &ctx.config;
    let mut problems: Vec<String> = Vec::new();
    if let Ok(doc) = ctx.load_doc() {
        problems.extend(unknown_config_keys(&doc));
    }
    problems.extend(base_problems_here(ctx));
    problems.extend(requires_problems(cfg));
    problems.extend(notify_problems(cfg));
    problems.extend(profile_problems(cfg));
    problems.extend(folder_problems(cfg.root.profile.keys(), "profiles"));
    problems.extend(folder_problems(cfg.root.machine.keys(), "machines"));
    for (layer, l) in cfg.all_layers() {
        problems.extend(name_problems(&layer, l));
    }
    problems.extend(areas::services::label_problems(ctx));
    problems.extend(index_problems(ctx));
    for (layer, l) in cfg.all_layers() {
        problems.extend(value_problems(&layer, l));
    }
    for (layer, l) in cfg.all_layers() {
        problems.extend(layer_problems(ctx, &layer, l));
    }
    problems.extend(app_domain_problems(cfg));
    problems.extend(machine_problems(ctx));
    problems.extend(areas::system::problems(ctx));
    problems.extend(own_cask_problems(ctx)?);
    problems.extend(catalog_problems(ctx));
    problems.extend(files_dir_problems(ctx));
    problems.extend(file_secret_problems(ctx)?);
    problems.extend(capture_problems(cfg));
    problems.extend(secret_problems(ctx)?);
    problems.extend(automation_problems(cfg));
    Ok(problems)
}

pub fn base_problems(cfg: &crate::config::Config) -> Vec<String> {
    let Some(base) = &cfg.base else {
        return Vec::new();
    };
    base.problem()
        .into_iter()
        .chain(base_key_problems(&base.doc))
        .collect()
}

pub fn base_problems_here(ctx: &Ctx) -> Vec<String> {
    let mut problems = base_problems(&ctx.config);
    let changed = ctx.config.base.as_ref().and_then(|base| base.problem());
    if let (Some(first), Some(_)) = (problems.first_mut(), changed) {
        if let Some(way) = crate::update_base::way_back(ctx) {
            first.push_str(&format!("; {way}"));
        }
    }
    problems
}

pub fn base_key_problems(doc: &toml_edit::DocumentMut) -> Vec<String> {
    let mut out = Vec::new();
    layer_keys(doc.as_table(), &format!("{BASE_FILE}: "), &mut out);
    out
}

fn requires_problems(cfg: &crate::config::Config) -> Vec<String> {
    match cfg.requires() {
        Some(need) if packages::compare(need, "0").is_none() => vec![format!(
            "[heimr] requires = {need:?} is not a version; write it like \"0.2.0\""
        )],
        _ => Vec::new(),
    }
}

fn folder_problems<'a>(names: impl Iterator<Item = &'a String>, dir: &str) -> Vec<String> {
    let mut first: std::collections::HashMap<String, &String> = std::collections::HashMap::new();
    let mut problems = Vec::new();
    for name in names {
        let folder = crate::ctx::safe_name(name);
        if crate::ctx::in_git(&folder) {
            problems.push(format!(
                "the files for {name:?} would lie in {dir}/{folder}, which belongs to Git, so heimr and Git skip them; rename it"
            ));
        }
        match first.get(&folder.to_lowercase()) {
            Some(other) => problems.push(format!(
                "{dir} {other:?} and {name:?} share the folder {dir}/{folder} in the repository, so their files would mix; rename one of them"
            )),
            None => {
                first.insert(folder.to_lowercase(), name);
            }
        }
    }
    problems
}

fn profile_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut problems = Vec::new();
    if cfg.machine_names().is_empty() {
        ui::note("no [machine.*] sections, so every Mac uses only the shared layer");
    }
    for (m, raw) in &cfg.root.machine {
        let mut seen: HashSet<&String> = HashSet::new();
        for p in &raw.profiles {
            if !cfg.root.profile.contains_key(p) {
                problems.push(format!("machine {m}: unknown profile {p:?}"));
            }
            if !seen.insert(p) {
                problems.push(format!("machine {m}: profile {p:?} is listed twice"));
            }
        }
    }
    problems
}

fn name_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    let domains = l
        .defaults
        .keys()
        .chain(l.defaults_host.keys())
        .chain(l.defaults_reset.keys())
        .chain(l.defaults_host_reset.keys())
        .chain(l.defaults_whole.keys())
        .map(|d| (d.as_str(), "defaults"))
        .chain(
            l.apps
                .values()
                .filter(|a| !a.domain.is_empty())
                .map(|a| (a.domain.as_str(), "apps")),
        );
    for (domain, section) in domains {
        if !areas::defaults::valid_domain(domain) {
            problems.push(format!(
                "{layer}: {section} domain {domain:?} is not a preference domain (no paths, no leading -, ~ or .)"
            ));
        }
    }
    if let Some(m) = &l.menubar {
        for n in m.hide_extras.iter().chain(&m.show_extras) {
            if !areas::menubar::valid_extra(n.strip_prefix('-').unwrap_or(n)) {
                problems.push(format!(
                    "{layer}: menubar {n:?} is not the name of a menu extra (no paths, no leading .)"
                ));
            }
        }
    }
    if let Some(p) = &l.packages {
        for m in &p.appstore {
            if let crate::config::MasSpec::Remove(s) = m {
                if !s.starts_with('-') {
                    problems.push(format!(
                        "{layer}: appstore entry {s:?} needs an id: {{ name = {s:?}, id = … }}"
                    ));
                }
            }
        }
    }
    problems.extend(areas::services::list_problems(layer, l));
    problems.extend(areas::default_apps::layer_problems(layer, l));
    problems
}

fn index_problems(ctx: &Ctx) -> Vec<String> {
    match search::load_index(ctx.sys) {
        Ok(Some(idx)) => {
            let mut problems = unknown_package_problems(&ctx.config, &idx);
            problems.extend(excluding_cask_problems(ctx, &idx));
            problems
        }
        Ok(None) => {
            ui::note("no Homebrew index found, package names were not checked");
            Vec::new()
        }
        Err(e) => {
            ui::note(&format!(
                "Homebrew index unreadable ({e:#}), package names were not checked"
            ));
            Vec::new()
        }
    }
}

fn unknown_package_problems(cfg: &crate::config::Config, idx: &search::Index) -> Vec<String> {
    cfg.all_packages()
        .into_iter()
        .flat_map(|(layer, p)| unknown_packages(&layer, p, idx))
        .collect()
}

pub fn unknown_packages(
    layer: &str,
    p: &crate::config::RawPackages,
    idx: &search::Index,
) -> Vec<String> {
    missing_names(p, idx)
        .filter(|(kind, name)| idx.now(*kind, name).is_none())
        .map(|(kind, name)| {
            format!(
                "{layer}: {} {name} is not in the Homebrew index",
                kind.package()
            )
        })
        .collect()
}

fn missing_names<'a>(
    p: &'a crate::config::RawPackages,
    idx: &'a search::Index,
) -> impl Iterator<Item = (search::Kind, &'a str)> {
    let formulae = p
        .formulae
        .iter()
        .map(|f| (search::Kind::Formula, f.as_str()));
    let casks = p.casks.iter();
    formulae
        .chain(casks.map(|c| (search::Kind::Cask, crate::config::cask_name(c))))
        .filter(|(_, name)| !name.starts_with('-') && !name.contains('/'))
        .filter(|(kind, name)| !idx.has(*kind, name))
}

fn lists(p: &crate::config::RawPackages, kind: search::Kind, name: &str) -> bool {
    match kind {
        search::Kind::Formula => p.formulae.iter().any(|f| f == name),
        search::Kind::Cask => p.casks.iter().any(|c| crate::config::cask_name(c) == name),
    }
}

fn other_name_notes(ctx: &Ctx) -> Vec<String> {
    let Ok(Some(idx)) = search::load_index(ctx.sys) else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    let all = ctx.config.all_packages();
    for (layer, p) in &all {
        for (kind, name) in missing_names(p, &idx) {
            let Some(now) = idx.now(kind, name) else {
                continue;
            };
            let alias = kind == search::Kind::Formula && idx.formula_aliases.contains_key(name);
            let for_all = ["shared", crate::base::LABEL];
            let mut reaching = all
                .iter()
                .filter(|(other, _)| other == layer || for_all.contains(&other.as_str()));
            let listed = reaching.any(|(_, p)| lists(p, kind, now));
            let kind = kind.package();
            let what = if alias {
                format!("{kind} {name} is another name for {now}")
            } else {
                format!("Homebrew renamed {kind} {name} to {now}")
            };
            let way = match listed {
                true => format!(", which is listed too; take {name} out"),
                false => "; list it under that name".to_string(),
            };
            notes.push(format!("{layer}: {what}{way}"));
        }
    }
    notes
}

pub fn machines_or_this(cfg: &crate::config::Config, ctx: &Ctx) -> Vec<String> {
    let mut machines = cfg.machine_names();
    if machines.is_empty() {
        machines.push(ctx.machine.clone());
    }
    machines
}

fn excluding_cask_problems(ctx: &Ctx, idx: &search::Index) -> Vec<String> {
    let cfg = &ctx.config;
    let mut machines = machines_or_this(cfg, ctx);
    machines.retain(|m| !cfg.controls(m));
    let mut pairs: BTreeMap<[String; 2], Vec<String>> = BTreeMap::new();
    let short = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    let now = |n: &str| {
        idx.listed_cask(n)
            .map_or_else(|| short(n), |p| p.name.clone())
    };
    for m in &machines {
        let Ok(d) = cfg.desired_for(m) else {
            continue;
        };
        for c in &d.casks {
            let Some(p) = idx.listed_cask(&c.name) else {
                continue;
            };
            for other in &p.conflicts {
                if let Some(x) = d.casks.iter().find(|x| now(&x.name) == now(other)) {
                    let mut pair = [short(&c.name), short(&x.name)];
                    pair.sort();
                    let who = pairs.entry(pair).or_default();
                    if !who.contains(m) {
                        who.push(m.clone());
                    }
                }
            }
        }
    }
    pairs
        .into_iter()
        .map(|([a, b], who)| {
            format!(
                "casks {a} and {b} exclude each other and {} {} both; Homebrew installs only one of them, so list just one",
                who.join(", "),
                if who.len() == 1 { "receives" } else { "receive" }
            )
        })
        .collect()
}

fn value_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems: Vec<String> = crate::config::split_domains(l)
        .into_iter()
        .map(|p| format!("{layer}: {p}"))
        .collect();
    for (domain, keys) in l.defaults.iter().chain(l.defaults_host.iter()) {
        for (k, v) in keys {
            if let Err(why) = plistutil::from_toml(v) {
                problems.push(format!("{layer}: defaults {domain} {k} holds {why}"));
            }
        }
    }
    if let Some(d) = &l.dock {
        for s in d.left.iter().flatten().chain(d.right.iter().flatten()) {
            let ok = matches!(s.as_str(), "spacer" | "spacer:small" | "spacer:flex" | "~")
                || s.starts_with('/')
                || s.starts_with("~/")
                || s.starts_with("other:");
            if !ok {
                problems.push(format!(
                    "{layer}: dock entry {s:?} is neither a path nor a spacer"
                ));
            }
        }
    }
    if let Some(f) = &l.files {
        for (path, mode) in &f.mode {
            match u32::from_str_radix(mode.trim_start_matches("0o"), 8) {
                Err(_) => problems.push(format!(
                    "{layer}: files mode for {path} is not octal: {mode}"
                )),
                Ok(m) if m > 0o7777 => problems.push(format!(
                    "{layer}: files mode {mode} for {path} is not a file mode; use a mode such as 600 or 644"
                )),
                Ok(m) if m & crate::areas::files::UNSAFE_MODE != 0 => problems.push(format!(
                    "{layer}: files mode {mode} for {path} sets setuid, setgid or sticky bits or lets group or others write; use a mode such as 600 or 644"
                )),
                Ok(_) => {}
            }
        }
    }
    problems
}

fn sound_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    for (k, v) in &l.headless {
        if let Err(e) = crate::areas::headless::to_val(k, v) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    let dir = l.files.as_ref().and_then(|f| f.dir.as_ref());
    if let Some(why) = dir.and_then(|d| crate::copies::dir_problem(d)) {
        problems.push(format!("{layer}: {why}"));
    }
    problems
}

fn layer_problems(ctx: &Ctx, layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = written_problems(layer, l);
    problems.extend(sound_problems(layer, l));
    if let Some(w) = &l.wallpaper {
        problems.extend(wallpaper_problems(ctx, layer, w));
    }
    problems.extend(pointer_problems(ctx, layer, l));
    problems
}

fn written_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    for (k, v) in &l.appearance {
        if let Err(e) = crate::areas::appearance::to_plist(k, v) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    if let Some(p) = &l.packages {
        problems.extend(package_text_problems(layer, p));
    }
    problems.extend(app_problems(layer, l));
    problems
}

pub fn text_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = name_problems(layer, l);
    problems.extend(value_problems(layer, l));
    problems.extend(written_problems(layer, l));
    problems
}

fn unusable_text(layer: &str, w: &crate::config::Wallpaper) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(p) = w.path.as_ref().filter(|p| p.chars().any(char::is_control)) {
        problems.push(format!(
            "{layer}: wallpaper path {p:?} contains control characters"
        ));
    }
    if let Some(u) = w
        .url
        .as_ref()
        .filter(|u| u.contains(['"', '\\']) || u.chars().any(char::is_control))
    {
        problems.push(format!(
            "{layer}: wallpaper url {u:?} contains quotes, backslashes or control characters"
        ));
    }
    problems
}

pub(crate) fn wallpaper_problems(
    ctx: &Ctx,
    layer: &str,
    w: &crate::config::Wallpaper,
) -> Vec<String> {
    let mut problems = Vec::new();
    if !["url", "file", "system", "path"].contains(&w.source.as_str()) {
        problems.push(format!(
            "{layer}: wallpaper source {:?} is not url, file, system or path",
            w.source
        ));
    }
    if w.source == "url" && w.url.is_none() {
        problems.push(format!("{layer}: wallpaper source url needs a url"));
    }
    if let (true, Some(u)) = (w.source == "url", &w.url) {
        if !u.starts_with("https://") {
            problems.push(format!(
                "{layer}: wallpaper url {u:?} is not https; heimr downloads pictures over https only"
            ));
        }
        match w.sha256.as_deref().map(str::trim) {
            None => problems.push(format!(
                "{layer}: wallpaper url needs sha256 so that a changed picture is refused; run `shasum -a 256` on the file to obtain it"
            )),
            Some(s) if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) => {
                problems.push(format!(
                    "{layer}: wallpaper sha256 {s:?} is not 64 hexadecimal digits; run `shasum -a 256` on the file to obtain it"
                ))
            }
            Some(_) => {}
        }
    }
    if w.source != "url" && w.path.is_none() {
        problems.push(format!(
            "{layer}: wallpaper source {} needs a path",
            w.source
        ));
    }
    if let (true, Some(p)) = (w.source == "file", &w.path) {
        if !ctx.sys.exists(&ctx.repo.join(p)) {
            problems.push(format!(
                "{layer}: wallpaper file {p} is missing from the repository"
            ));
        }
    }
    problems.extend(unusable_text(layer, w));
    if problems.is_empty() {
        if let Err(e) = crate::areas::wallpaper::target(ctx, w) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    problems
}

fn unreadable_plist(ctx: &Ctx, rel: &str) -> Option<&'static str> {
    let bytes = ctx.sys.read(&ctx.repo.join(rel)).ok().flatten();
    let bytes = bytes.unwrap_or_default();
    match plistutil::try_parse_dict(&bytes) {
        Some(_) => None,
        None => Some(plistutil::why_not(&bytes)),
    }
}

fn repo_plist_problem(ctx: &Ctx, rel: &str) -> Option<String> {
    if crate::ctx::in_git(rel) {
        return Some(format!(
            "{rel:?} lies in .git, where Git keeps its own files"
        ));
    }
    if !crate::ctx::safe_rel(rel) {
        return Some(format!("{rel:?} is not a path inside the repository"));
    }
    if let Some(link) = crate::copies::repo_link(ctx, rel) {
        return Some(format!(
            "{rel} lies behind the symbolic link {}, and heimr reads nothing through it",
            link.display()
        ));
    }
    if !ctx.sys.exists(&ctx.repo.join(rel)) {
        return Some(format!("{rel} is missing from the repository"));
    }
    unreadable_plist(ctx, rel).map(|why| format!("{rel} {why}"))
}

fn pointer_problems(ctx: &Ctx, layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let terminal = l.terminal.iter().filter_map(|t| {
        let why = repo_plist_problem(ctx, &t.plist).or_else(|| terminal_secret(ctx, &t.plist))?;
        Some(format!("{layer}: terminal plist {why}"))
    });
    let whole = l.defaults_whole.iter().filter_map(|(domain, rel)| {
        let why = repo_plist_problem(ctx, rel).or_else(|| whole_domain_secret(ctx, domain, rel))?;
        Some(format!("{layer}: defaults_whole {domain}: {why}"))
    });
    terminal.chain(whole).collect()
}

fn plist_secret(ctx: &Ctx, rel: &str) -> Option<String> {
    let bytes = ctx.sys.read(&ctx.repo.join(rel)).ok().flatten()?;
    files::key_or_token_in_plist(&bytes)
}

fn terminal_secret(ctx: &Ctx, rel: &str) -> Option<String> {
    let why = plist_secret(ctx, rel)?;
    Some(format!(
        "{rel} {why}; remove it from the file, or remove [terminal] from {CONFIG_FILE} and the file from the repository"
    ))
}

fn whole_domain_secret(ctx: &Ctx, domain: &str, rel: &str) -> Option<String> {
    let why = plist_secret(ctx, rel)?;
    Some(format!(
        "{rel} {why}; remove {domain} from [defaults_whole] and the file from the repository"
    ))
}

pub(crate) fn names_heimr(cargo: &str) -> bool {
    let kind = packages::PackageKind::Cargo;
    let name = cargo.trim_start_matches('-');
    packages::same_package(kind, tool_version(kind, name).unwrap_or(name), "heimr")
}

fn package_text_problems(layer: &str, p: &crate::config::RawPackages) -> Vec<String> {
    let mut problems = Vec::new();
    let tokens = p
        .formulae
        .iter()
        .map(String::as_str)
        .chain(p.casks.iter().map(crate::config::cask_name))
        .chain(p.taps.iter().map(crate::config::tap_name));
    for t in tokens {
        if !packages::safe_token(t) {
            problems.push(format!(
                "{layer}: package name {t:?} has characters Homebrew names never have"
            ));
        } else if t.chars().any(|c| c.is_ascii_uppercase()) {
            problems.push(format!(
                "{layer}: package name {t:?} has capital letters; Homebrew lists it as {}",
                t.to_lowercase()
            ));
        }
    }
    let texts = p
        .vscode
        .iter()
        .chain(p.cargo.iter())
        .chain(p.go.iter())
        .chain(p.npm.iter())
        .chain(p.uv.iter())
        .map(String::as_str)
        .chain(p.appstore.iter().filter_map(|m| match m {
            crate::config::MasSpec::Full { name, .. } => Some(name.as_str()),
            crate::config::MasSpec::Remove(_) => None,
        }))
        .chain(p.casks.iter().filter_map(|c| match c {
            crate::config::CaskSpec::Full { appdir, .. } => appdir.as_deref(),
            crate::config::CaskSpec::Name(_) => None,
        }));
    for t in texts {
        if !packages::safe_text(t) {
            problems.push(format!(
                "{layer}: package entry {t:?} contains control characters"
            ));
        }
    }
    for c in p.cargo.iter().filter(|c| names_heimr(c)) {
        problems.push(format!(
            "{layer}: cargo entry {c:?} names heimr itself and would install or remove the crates.io package of that name; use heimr upgrade instead"
        ));
    }
    problems
}

fn app_problems(layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    for (name, a) in &l.apps {
        if let Some(process) = &a.process {
            if !safe_process(process) {
                problems.push(format!(
                    "{layer}: apps.{name} process {process:?} is not something heimr restarts"
                ));
            }
        }
        for (k, v) in &a.values {
            if let Err(why) = plistutil::from_toml(v) {
                problems.push(format!("{layer}: apps.{name} {k} holds {why}"));
            }
        }
    }
    problems
}

fn app_domain_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut app_names: Vec<&String> = cfg
        .all_layers()
        .into_iter()
        .flat_map(|(_, l)| l.apps.keys())
        .collect();
    app_names.sort();
    app_names.dedup();
    app_names
        .into_iter()
        .filter(|name| {
            !cfg.all_layers().into_iter().any(|(_, l)| {
                l.apps
                    .get(*name)
                    .map(|a| !a.domain.is_empty())
                    .unwrap_or(false)
            })
        })
        .map(|name| format!("apps.{name} has no domain in any layer"))
        .collect()
}

fn machine_problems(ctx: &Ctx) -> Vec<String> {
    machines_or_this(&ctx.config, ctx)
        .iter()
        .filter_map(|m| {
            ctx.config
                .desired_for(m)
                .err()
                .map(|e| format!("machine {m}: {e:#}"))
        })
        .collect()
}

fn own_cask_problems(ctx: &Ctx) -> Result<Vec<String>> {
    let cfg = &ctx.config;
    let own = crate::casks::own_casks(ctx)?;
    let mut problems = Vec::new();
    match &ctx.tap {
        Some((tap, _)) => {
            for (layer, p) in cfg.all_packages() {
                for c in &p.casks {
                    let name = crate::config::cask_name(c);
                    if let Some(rest) = name.strip_prefix(&format!("{tap}/")) {
                        if !own.iter().any(|(o, _)| o == rest) {
                            problems.push(format!("{layer}: cask {name} has no Casks/{rest}.rb in this repository"));
                        }
                    }
                }
            }
            for (o, cask) in &own {
                if cfg.layers_with_package(
                    crate::areas::packages::PackageKind::Cask,
                    &format!("{tap}/{o}"),
                ).is_empty() {
                    ui::note(&format!("Casks/{} is not listed anywhere; heimr add {o} lists it", cask.file));
                }
            }
        }
        None if !own.is_empty() => problems.push(format!(
            "Casks/ holds {} but there is no [tap] section; add [tap] name = \"you/mac\" so Homebrew can install from this repository",
            n(own.len(), "cask", "casks")
        )),
        None => {}
    }
    Ok(problems)
}

fn catalog_problems(ctx: &Ctx) -> Vec<String> {
    ctx.config
        .root
        .settings
        .catalog
        .as_ref()
        .and_then(|_| crate::docs::catalog_path(ctx).err())
        .into_iter()
        .collect()
}

fn files_dir_problems(ctx: &Ctx) -> Vec<String> {
    let mut owned: Vec<&String> = Vec::new();
    for (_, l) in ctx.config.all_layers() {
        owned.extend(l.terminal.iter().map(|t| &t.plist));
        owned.extend(l.defaults_whole.values());
        owned.extend(l.wallpaper.iter().filter_map(|w| w.path.as_ref()));
    }
    let dirs = ctx.config.files_dirs();
    let managed = ctx.config.managed_machines();
    let mut problems = Vec::new();
    for (dir, macs) in &dirs {
        let macs: Vec<&str> = macs
            .iter()
            .filter(|m| managed.contains(m))
            .map(String::as_str)
            .collect();
        let unread = macs.is_empty() && !managed.is_empty();
        if unread || crate::copies::dir_problem(dir).is_some() {
            continue;
        }
        let prefix = format!("{dir}/");
        let of = if dirs.len() == 1 || macs.is_empty() {
            String::new()
        } else {
            format!(" of {}", macs.join(", "))
        };
        for o in &owned {
            if areas::norm_rel(o).starts_with(&prefix) {
                problems.push(format!(
                    "files.dir {dir:?}{of} contains {o}, which would be written into ~ as a dotfile"
                ));
            }
        }
    }
    problems
}

fn file_secret_problems(ctx: &Ctx) -> Result<Vec<String>> {
    use crate::copies::{dir_problem, layer_folders, repo_link, Folder};
    let folders = layer_folders(ctx)?;
    let missing = folders.iter().all(|f| matches!(f.folder, Folder::Missing));
    if missing && dir_problem(&ctx.desired.files_dir).is_none() {
        ui::note(&format!(
            "{} does not exist, no files are managed",
            ctx.repo.join(&ctx.desired.files_dir).display()
        ));
    }
    let audit = crate::secrets::upkeep::Audit::new(ctx);
    let mut problems = audit.unmanaged(&folders);
    problems.extend(crate::copies::clashes(ctx, &folders).here);
    for f in &folders {
        let Folder::Files(files) = &f.folder else {
            continue;
        };
        for rel in files {
            let at = format!("{}/{rel}", f.rel);
            if repo_link(ctx, &at).is_some() {
                continue;
            }
            let Some(bytes) = ctx.sys.read(&ctx.repo.join(&at))? else {
                continue;
            };
            if let Some(problem) = audit.problem(f, rel, &bytes) {
                if !problems.contains(&problem) {
                    problems.push(problem);
                }
            }
        }
    }
    Ok(problems)
}

fn capture_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut problems = Vec::new();
    for area in cfg.root.capture.keys() {
        if area != "default" && AreaKind::parse(area).is_none() {
            problems.push(format!("[capture] {area} is not an area"));
        }
        if let Err(e) = cfg.capture_default(area) {
            problems.push(format!("{e}"));
        }
    }
    problems
}

pub const NOT_A_SECRET: &str = "# heimr: not a secret";

fn url_credentials(value: &str) -> bool {
    value.match_indices("://").any(|(i, _)| {
        let scheme = value[..i].to_lowercase();
        let web = scheme.ends_with("http") || scheme.ends_with("https");
        let rest = &value[i + 3..];
        let host = rest.split(['/', '"', ' ', '?', '#']).next().unwrap_or("");
        let login = host.rsplit_once('@').map(|(login, _)| login);
        let after = rest[host.len()..].split(['"', '\'', ' ']).next();
        let after = format!("https://host{}", after.unwrap_or_default());
        let mail = scheme.ends_with("mailto");
        login.is_some_and(|login| web || !mail && password_in(login))
            || crate::agent::without_login(&after) != after
    })
}

fn password_in(login: &str) -> bool {
    login.split_once(':').is_some_and(|(_, password)| {
        let after_port = password.trim_start_matches(|c: char| c.is_ascii_digit());
        let next_address = after_port.len() < password.len() && after_port.starts_with(',');
        !password.is_empty() && !next_address && !crate::agent::filled_in_later(password)
    })
}

fn secret_data(data: &[u8]) -> bool {
    files::key_or_token_in_data(data).is_some() || url_credentials(&String::from_utf8_lossy(data))
}

type Quotes = Option<&'static str>;

pub struct ConfigLine {
    pub text: String,
    opens: usize,
    before: Quotes,
    after: Quotes,
}

impl ConfigLine {
    pub fn how_to_mark(&self, holds: impl Fn(&str) -> bool) -> String {
        let before_the_text = self.after.is_some() && holds(&self.text[..self.opens]);
        let quotes = match before_the_text {
            true => self.before,
            false => self.after.or(self.before),
        };
        match quotes {
            Some(quotes) => format!("write {NOT_A_SECRET} after the closing {quotes}"),
            None if before_the_text => format!(
                "write the value on a line of its own and end that line with {NOT_A_SECRET}"
            ),
            None => format!("end the line with {NOT_A_SECRET}"),
        }
    }
}

struct Read<'t> {
    open: Quotes,
    opens: usize,
    comment: Option<&'t str>,
}

fn after_closing(text: &str, quotes: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        if c == '\\' && quotes.starts_with('"') {
            chars.next();
        } else if text[at..].starts_with(quotes) {
            let rest = &text[at + quotes.len()..];
            let more = rest.chars().take_while(|next| *next == c).count();
            return Some(at + quotes.len() + more.min(quotes.len() - 1));
        }
    }
    None
}

fn read_line(line: &str, mut open: Quotes) -> Read<'_> {
    let read = |open, opens, comment| Read {
        open,
        opens,
        comment,
    };
    let (mut rest, mut opens) = (line, 0);
    loop {
        if let Some(quotes) = open {
            let Some(end) = after_closing(rest, quotes) else {
                return read(open, opens, None);
            };
            rest = &rest[end..];
        }
        let Some(at) = rest.find(['#', '"', '\'']) else {
            return read(None, 0, None);
        };
        rest = &rest[at..];
        if rest.starts_with('#') {
            return read(None, 0, Some(rest));
        }
        opens = line.len() - rest.len();
        let many = ["\"\"\"", "'''"];
        open = many.into_iter().find(|quotes| rest.starts_with(quotes));
        rest = match open {
            Some(quotes) => &rest[quotes.len()..],
            None => {
                let (quote, text) = rest.split_at(1);
                match after_closing(text, quote) {
                    Some(end) => &text[end..],
                    None => return read(None, 0, None),
                }
            }
        };
    }
}

pub fn config_lines(text: &str) -> Vec<ConfigLine> {
    let mut out: Vec<ConfigLine> = Vec::new();
    let (mut open, mut first) = (None, 0);
    for text in text.lines() {
        let line = read_line(text, open);
        let marked = line.comment.is_some_and(|c| c.contains(NOT_A_SECRET));
        if marked && open.is_some() {
            let opens = out[first].opens;
            out[first].text.truncate(opens);
            out[first + 1..].iter_mut().for_each(|l| l.text.clear());
        }
        if line.open.is_some() && (open.is_none() || line.opens > 0) {
            first = out.len();
        }
        out.push(ConfigLine {
            text: if marked { "" } else { text }.to_string(),
            opens: line.opens,
            before: open,
            after: line.open,
        });
        open = line.open;
    }
    out
}

fn secret_in(line: &str) -> Option<String> {
    files::key_or_token(line.as_bytes()).or_else(|| secret_by_key(line))
}

fn secret_by_key(line: &str) -> Option<String> {
    if line.trim_start().starts_with('#') {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    if url_credentials(value) {
        return Some("holds a user name or token inside a URL".into());
    }
    let data = crate::values::data_in_line(line);
    if data.iter().any(|d| secret_data(d)) {
        return Some("holds binary data with what looks like a secret".into());
    }
    let key = key.trim().trim_matches('"').to_lowercase();
    let name = key.rsplit('.').next().unwrap_or(&key);
    let suspicious = ["password", "passwd", "secret", "token", "api_key", "apikey"];
    if !suspicious.iter().any(|s| name.contains(s)) {
        return None;
    }
    let value = value.trim().trim_matches('"');
    let path = value.starts_with('/') || value.starts_with("~/") || value.starts_with("files/");
    let long = data.iter().any(|d| d.len() >= 16)
        || value.len() >= 16 && !value.starts_with('[') && !value.starts_with('{');
    (long && !path).then(|| "looks like a secret".into())
}

pub fn secrets_in(file: &str, text: &str) -> Vec<String> {
    let lines = config_lines(text).into_iter().enumerate();
    lines
        .filter_map(|(i, line)| {
            let why = secret_in(&line.text)?;
            let mark = line.how_to_mark(|part| secret_in(part).is_some());
            Some(format!(
                "{file}:{}: {why}; if that is a false alarm, {mark}",
                i + 1
            ))
        })
        .collect()
}

fn secret_problems(ctx: &Ctx) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for file in [CONFIG_FILE, BASE_FILE] {
        if let Some(bytes) = ctx.sys.read(&ctx.repo.join(file))? {
            problems.extend(secrets_in(file, &String::from_utf8_lossy(&bytes)));
        }
    }
    Ok(problems)
}

fn automation_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(m) = cfg
        .root
        .automation
        .remote
        .as_deref()
        .filter(|m| crate::remote::Mode::parse(m).is_none())
    {
        problems.push(format!(
            "[automation] remote: {m:?} is not off, read, settings or manage; until it is, no Mac takes requests"
        ));
    }
    for area in &cfg.root.automation.auto_apply {
        match AreaKind::parse(area) {
            None => problems.push(format!("[automation] auto_apply: {area} is not an area")),
            Some(a) if !a.unattended() => problems.push(format!(
                "[automation] auto_apply: the agent never applies {area}; remove it from the list"
            )),
            Some(_) => {}
        }
    }
    problems
}

fn staged_value_problems(ctx: &Ctx, cfg: &crate::config::Config) -> Vec<String> {
    let mut out = requires_problems(cfg);
    if !cfg.machine_names().is_empty() {
        out.extend(profile_problems(cfg));
    }
    out.extend(folder_problems(cfg.root.profile.keys(), "profiles"));
    out.extend(folder_problems(cfg.root.machine.keys(), "machines"));
    for (layer, l) in cfg.all_layers() {
        out.extend(text_problems(&layer, l));
        out.extend(sound_problems(&layer, l));
    }
    out.extend(app_domain_problems(cfg));
    if let Ok(staged) = ctx.with_config(cfg.clone()) {
        out.extend(areas::system::problems(&staged));
    }
    out.extend(capture_problems(cfg));
    out.extend(automation_problems(cfg));
    out
}

fn staged_problems(ctx: &Ctx, known: &[String]) -> Vec<String> {
    let dir = ctx.repo.to_string_lossy().into_owned();
    let spec = format!(":./{CONFIG_FILE}");
    let git = |args: &[&str]| ctx.sys.run("git", &[&["-C", dir.as_str()], args].concat());
    if let Err(e) = crate::repo::plain_config((ctx.sys, &ctx.repo), &git, "") {
        return vec![format!("staged {CONFIG_FILE}: {e:#}")];
    }
    let shown = match ctx.sys.run("git", &["-C", &dir, "show", &spec]) {
        Ok(o) if o.ok() => o.stdout_str(),
        _ => return vec![],
    };
    let base = match crate::base::in_repo(ctx.sys, &ctx.repo, "") {
        Ok(base) => base,
        Err(e) => return vec![format!("staged {BASE_FILE}: {e:#}")],
    };
    let cfg = match crate::config::Config::parse(&shown) {
        Ok(c) => c.with_base(base),
        Err(e) => return vec![format!("staged {CONFIG_FILE}: {e:#}")],
    };
    let staged_base = base_problems(&cfg);
    let mut out: Vec<String> = match shown.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => unknown_config_keys(&doc)
            .into_iter()
            .map(|p| format!("staged {CONFIG_FILE}: {p}"))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.extend(staged_base.into_iter().map(|p| format!("staged: {p}")));
    out.extend(
        notify_problems(&cfg)
            .into_iter()
            .map(|p| format!("staged {CONFIG_FILE}: {p}")),
    );
    out.extend(
        staged_value_problems(ctx, &cfg)
            .into_iter()
            .filter(|p| !known.contains(p))
            .map(|p| format!("staged {CONFIG_FILE}: {p}")),
    );
    out.extend(machines_or_this(&cfg, ctx).iter().filter_map(|m| {
        cfg.desired_for(m)
            .err()
            .map(|e| format!("staged {CONFIG_FILE}, machine {m}: {e:#}"))
    }));
    out
}

fn notify_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut out = Vec::new();
    for (kind, url) in &cfg.root.automation.notify {
        if !matches!(kind.as_str(), "ntfy" | "webhook") {
            out.push(format!(
                "[automation] notify {kind:?} is not a kind heimr sends (ntfy or webhook)"
            ));
        }
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            out.push(format!(
                "[automation] notify {kind}: {url:?} is not an http(s) URL"
            ));
        }
    }
    out
}

pub fn trust_notes(ctx: &Ctx) -> Vec<String> {
    if !ctx.is_managed(AreaKind::Packages) {
        return Vec::new();
    }
    let claims = ctx.config.trust_claims();
    crate::taps::untrusted_taps(ctx)
        .into_iter()
        .filter(|(tap, _)| !claims.iter().any(|c| c.eq_ignore_ascii_case(tap)))
        .map(|(tap, steps)| trust_note(&tap, &steps))
        .collect()
}

pub(crate) fn trust_note(tap: &str, steps: &crate::taps::TrustSteps) -> String {
    format!(
        "Homebrew installs nothing from the tap {tap} until it is trusted on this Mac; {}, then run {}",
        steps.look, steps.command
    )
}

pub fn check(ctx: &Ctx, staged: bool) -> Result<i32> {
    let mut problems = problems(ctx)?;
    if staged {
        problems.extend(staged_problems(ctx, &problems));
        problems.extend(staged_secrets(ctx).into_iter().map(|p| p.text));
    } else {
        problems.extend(crate::repo::unusable_elsewhere(ctx));
    }
    for note in config_notes(ctx) {
        ui::note(&note);
    }
    for note in areas::default_apps::type_notes(ctx, &machines_or_this(&ctx.config, ctx)) {
        ui::left_out_note(&note);
    }
    for note in other_name_notes(ctx) {
        ui::left_out_note(&note);
    }
    for note in areas::system::zones::notes(ctx) {
        ui::note(&note);
    }
    for tap in ctx.config.trust_claims() {
        ui::note(&format!(
            "trusted = true on the tap {tap} is ignored: Homebrew asks once on each Mac, and brew trust --tap {tap} answers it"
        ));
    }
    if problems.is_empty() {
        ui::done(
            Mark::Ok,
            &format!(
                "{} parses; machine {} resolves with {}.",
                CONFIG_FILE,
                ctx.machine,
                n(ctx.profiles.len(), "profile", "profiles")
            ),
        );
        Ok(0)
    } else {
        for p in &problems {
            ui::mark(Mark::Fail, p);
        }
        ui::done(
            Mark::Fail,
            &format!("{}.", n(problems.len(), "problem", "problems")),
        );
        Ok(1)
    }
}
