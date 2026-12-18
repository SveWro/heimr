use super::*;

const LAYER_KEYS: [&str; 15] = [
    "packages",
    "defaults",
    "defaults_host",
    "defaults_reset",
    "defaults_whole",
    "apps",
    "appearance",
    "headless",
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
        unknown_keys(t, &["dir", "early", "mode"], &format!("{at}files."), out);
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
    if let Some(t) = sub("menubar") {
        unknown_keys(
            t,
            &["hide_extras", "show_extras"],
            &format!("{at}menubar."),
            out,
        );
    }
    if let Some(t) = sub("dock") {
        unknown_keys(t, &["left", "right"], &format!("{at}dock."), out);
    }
    if let Some(t) = sub("terminal") {
        unknown_keys(t, &["plist"], &format!("{at}terminal."), out);
    }
    if let Some(t) = sub("sudo") {
        unknown_keys(t, &["touch_id"], &format!("{at}sudo."), out);
    }
    if let Some(t) = sub("wallpaper") {
        unknown_keys(
            t,
            &["source", "url", "sha256", "path", "title"],
            &format!("{at}wallpaper."),
            out,
        );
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
        ("machine", &["profiles", "ssh"][..]),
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
    problems.extend(requires_problems(cfg));
    problems.extend(notify_problems(cfg));
    problems.extend(profile_problems(cfg));
    for (layer, l) in cfg.all_layers() {
        problems.extend(name_problems(&layer, l));
    }
    problems.extend(index_problems(ctx));
    for (layer, l) in cfg.all_layers() {
        problems.extend(value_problems(&layer, l));
    }
    for (layer, l) in cfg.all_layers() {
        problems.extend(layer_problems(ctx, &layer, l));
    }
    problems.extend(app_domain_problems(cfg));
    problems.extend(machine_problems(ctx));
    problems.extend(own_cask_problems(ctx)?);
    problems.extend(catalog_problems(ctx));
    problems.extend(files_dir_problems(ctx));
    problems.extend(file_secret_problems(ctx)?);
    problems.extend(capture_problems(cfg));
    problems.extend(secret_problems(ctx)?);
    problems.extend(automation_problems(cfg));
    Ok(problems)
}

fn requires_problems(cfg: &crate::config::Config) -> Vec<String> {
    match cfg.requires() {
        Some(need) if packages::compare(need, "0").is_none() => vec![format!(
            "[heimr] requires = {need:?} is not a version; write it like \"0.2.0\""
        )],
        _ => Vec::new(),
    }
}

fn profile_problems(cfg: &crate::config::Config) -> Vec<String> {
    let mut problems = Vec::new();
    if cfg.machine_names().is_empty() {
        ui::note("no [machine.*] sections; every Mac gets the shared layer only");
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
    let mut problems = Vec::new();
    for (layer, p) in cfg.all_packages() {
        for f in &p.formulae {
            if f.starts_with('-') || f.contains('/') {
                continue;
            }
            if !idx.has(search::Kind::Formula, f) {
                let hint = match (idx.formula_aliases.get(f), idx.formula_renames.get(f)) {
                    (Some(t), _) => format!(
                        " (another name for {t}; list {t}, because Homebrew installs it under that name)"
                    ),
                    (None, Some(t)) => format!(" (renamed to {t})"),
                    (None, None) => String::new(),
                };
                problems.push(format!(
                    "{layer}: formula {f} is not in the Homebrew index{hint}"
                ));
            }
        }
        for c in &p.casks {
            let name = crate::config::cask_name(c);
            if name.starts_with('-') || name.contains('/') {
                continue;
            }
            if !idx.has(search::Kind::Cask, name) {
                let hint = idx
                    .cask_renames
                    .get(name)
                    .map(|t| format!(" (renamed to {t})"))
                    .unwrap_or_default();
                problems.push(format!(
                    "{layer}: cask {name} is not in the Homebrew index{hint}"
                ));
            }
        }
    }
    problems
}

fn machines_or_this(cfg: &crate::config::Config, ctx: &Ctx) -> Vec<String> {
    let mut machines = cfg.machine_names();
    if machines.is_empty() {
        machines.push(ctx.machine.clone());
    }
    machines
}

fn excluding_cask_problems(ctx: &Ctx, idx: &search::Index) -> Vec<String> {
    let cfg = &ctx.config;
    let machines = machines_or_this(cfg, ctx);
    let mut pairs: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let short = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    for m in &machines {
        let Ok(d) = cfg.desired_for(m) else {
            continue;
        };
        for c in &d.casks {
            let Some(p) = idx.get(search::Kind::Cask, &short(&c.name)) else {
                continue;
            };
            for other in &p.conflicts {
                if d.casks.iter().any(|x| short(&x.name) == short(other)) {
                    let pair = if short(&c.name) < short(other) {
                        (short(&c.name), short(other))
                    } else {
                        (short(other), short(&c.name))
                    };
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
        .map(|((a, b), who)| {
            format!(
                "casks {a} and {b} exclude each other and {} {} both; Homebrew installs only one of them, so list just one",
                who.join(", "),
                if who.len() == 1 { "gets" } else { "get" }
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
            if plistutil::toml_to_plist(v).is_none() {
                problems.push(format!(
                    "{layer}: defaults {domain} {k} holds a TOML date, which heimr cannot write as a preference"
                ));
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

fn layer_problems(ctx: &Ctx, layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    for (k, v) in &l.appearance {
        if let Err(e) = crate::areas::appearance::to_plist(k, v) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    for (k, v) in &l.headless {
        if let Err(e) = crate::areas::headless::to_val(k, v) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    if let Some(w) = &l.wallpaper {
        problems.extend(wallpaper_problems(ctx, layer, w));
    }
    problems.extend(pointer_problems(ctx, layer, l));
    if let Some(dir) = l.files.as_ref().and_then(|f| f.dir.as_ref()) {
        if !crate::ctx::safe_rel(dir) {
            problems.push(format!(
                "{layer}: files.dir {dir:?} is not a folder inside the repository"
            ));
        }
    }
    if let Some(p) = &l.packages {
        problems.extend(package_text_problems(layer, p));
    }
    problems.extend(app_problems(layer, l));
    problems
}

fn wallpaper_problems(ctx: &Ctx, layer: &str, w: &crate::config::Wallpaper) -> Vec<String> {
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
                "{layer}: wallpaper url needs sha256 so that a changed picture is refused; run `shasum -a 256` on the file to get it"
            )),
            Some(s) if s.len() != 64 || !s.chars().all(|c| c.is_ascii_hexdigit()) => {
                problems.push(format!(
                    "{layer}: wallpaper sha256 {s:?} is not 64 hexadecimal digits; run `shasum -a 256` on the file to get it"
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
    for text in [&w.path, &w.url].into_iter().flatten() {
        if text.contains('"') || text.contains('\\') || text.contains('\n') {
            problems.push(format!(
                "{layer}: wallpaper path {text:?} contains quotes or backslashes"
            ));
        }
    }
    if problems.is_empty() {
        if let Err(e) = crate::areas::wallpaper::target(ctx, w) {
            problems.push(format!("{layer}: {e}"));
        }
    }
    problems
}

fn pointer_problems(ctx: &Ctx, layer: &str, l: &crate::config::RawLayer) -> Vec<String> {
    let mut problems = Vec::new();
    if let Some(t) = &l.terminal {
        if !crate::ctx::safe_rel(&t.plist) {
            problems.push(format!(
                "{layer}: terminal plist {:?} is not a path inside the repository",
                t.plist
            ));
        } else if !ctx.sys.exists(&ctx.repo.join(&t.plist)) {
            problems.push(format!(
                "{layer}: terminal plist {} is missing from the repository",
                t.plist
            ));
        }
    }
    for (domain, rel) in &l.defaults_whole {
        if !crate::ctx::safe_rel(rel) {
            problems.push(format!(
                "{layer}: defaults_whole {domain}: {rel:?} is not a path inside the repository"
            ));
        } else if !ctx.sys.exists(&ctx.repo.join(rel)) {
            problems.push(format!(
                "{layer}: defaults_whole {domain}: {rel} is missing from the repository"
            ));
        }
    }
    problems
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
                "{layer}: package name {t:?} has capital letters; Homebrew lists it as {}, so heimr would never find it installed",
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
    for c in p
        .cargo
        .iter()
        .filter(|c| c.trim_start_matches('-') == "heimr")
    {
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
            if plistutil::toml_to_plist(v).is_none() {
                problems.push(format!(
                    "{layer}: apps.{name} {k} holds a TOML date, which heimr cannot write as a preference"
                ));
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
    let own: Vec<String> = crate::casks::own_casks(ctx)?
        .into_iter()
        .map(|(t, _)| t)
        .collect();
    let mut problems = Vec::new();
    match &ctx.tap {
        Some((tap, _)) => {
            for (layer, p) in cfg.all_packages() {
                for c in &p.casks {
                    let name = crate::config::cask_name(c);
                    if let Some(rest) = name.strip_prefix(&format!("{tap}/")) {
                        if !own.iter().any(|o| o == rest) {
                            problems.push(format!("{layer}: cask {name} has no Casks/{rest}.rb in this repository"));
                        }
                    }
                }
            }
            for o in &own {
                if cfg.layers_with_package(
                    crate::areas::packages::PackageKind::Cask,
                    &format!("{tap}/{o}"),
                ).is_empty() {
                    ui::note(&format!("Casks/{o}.rb is not listed anywhere; heimr add {o} lists it"));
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
    let files_dir = ctx.desired.files_dir.trim_end_matches('/').to_string();
    if files_dir.is_empty() || files_dir == "." || files_dir == "files" {
        return vec![format!(
            "files.dir {files_dir:?} would mirror the whole repository into ~; use a folder such as files/home"
        )];
    }
    let prefix = format!("{files_dir}/");
    let mut owned: Vec<String> = Vec::new();
    for (_, l) in ctx.config.all_layers() {
        owned.extend(l.terminal.iter().map(|t| t.plist.clone()));
        owned.extend(l.defaults_whole.values().cloned());
        if let Some(w) = &l.wallpaper {
            owned.extend(w.path.clone());
        }
    }
    owned
        .into_iter()
        .filter(|o| o.starts_with(&prefix))
        .map(|o| {
            format!(
                "files.dir {files_dir:?} contains {o}, which would be written into ~ as a dotfile"
            )
        })
        .collect()
}

fn file_secret_problems(ctx: &Ctx) -> Result<Vec<String>> {
    let dirs: Vec<_> = crate::copies::all_dirs(ctx)
        .into_iter()
        .filter(|d| ctx.sys.is_dir(d))
        .collect();
    if dirs.is_empty() {
        ui::note(&format!(
            "{} does not exist, no files are managed",
            ctx.repo.join(&ctx.desired.files_dir).display()
        ));
    }
    let mut problems = Vec::new();
    for dir in dirs {
        for rel in ctx.sys.list_files(&dir)? {
            let Some(bytes) = ctx.sys.read(&dir.join(&rel))? else {
                continue;
            };
            if let Some(why) = crate::areas::files::secret(&rel.to_string_lossy(), &bytes) {
                problems.push(format!(
                    "files: {} {why}; take it out of the repository",
                    dir.join(&rel).display()
                ));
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
        if !value[..i].ends_with("http") && !value[..i].ends_with("https") {
            return false;
        }
        let rest = &value[i + 3..];
        let host = rest.split(['/', '"', ' ', '?']).next().unwrap_or("");
        host.contains('@')
    })
}

fn secret_in(line: &str) -> Option<&'static str> {
    if line.trim_start().starts_with('#') || line.contains(NOT_A_SECRET) {
        return None;
    }
    let (key, value) = line.split_once('=')?;
    if url_credentials(value) {
        return Some("holds a user name or token inside a URL");
    }
    let key = key.trim().trim_matches('"').to_lowercase();
    let name = key.rsplit('.').next().unwrap_or(&key);
    let suspicious = ["password", "passwd", "secret", "token", "api_key", "apikey"];
    if !suspicious.iter().any(|s| name.contains(s)) {
        return None;
    }
    let value = value.trim().trim_matches('"');
    let path = value.starts_with('/') || value.starts_with("~/") || value.starts_with("files/");
    let long = value.len() >= 16 && !value.starts_with('[') && !value.starts_with('{');
    (long && !path).then_some("looks like a secret")
}

fn secret_problems(ctx: &Ctx) -> Result<Vec<String>> {
    let Some(bytes) = ctx.sys.read(&ctx.config_path())? else {
        return Ok(Vec::new());
    };
    let text = String::from_utf8_lossy(&bytes);
    Ok(text
        .lines()
        .enumerate()
        .filter_map(|(i, line)| {
            secret_in(line).map(|why| {
                format!(
                    "{CONFIG_FILE}:{}: {why}; if that is a false alarm, end the line with {NOT_A_SECRET}",
                    i + 1
                )
            })
        })
        .collect())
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

fn staged_problems(ctx: &Ctx) -> Vec<String> {
    let dir = ctx.repo.to_string_lossy().into_owned();
    let spec = format!(":./{CONFIG_FILE}");
    let shown = match ctx.sys.run("git", &["-C", &dir, "show", &spec]) {
        Ok(o) if o.ok() => o.stdout_str(),
        _ => return vec![],
    };
    let cfg = match crate::config::Config::parse(&shown) {
        Ok(c) => c,
        Err(e) => return vec![format!("staged {CONFIG_FILE}: {e:#}")],
    };
    let mut out: Vec<String> = match shown.parse::<toml_edit::DocumentMut>() {
        Ok(doc) => unknown_config_keys(&doc)
            .into_iter()
            .map(|p| format!("staged {CONFIG_FILE}: {p}"))
            .collect(),
        Err(_) => Vec::new(),
    };
    out.extend(
        notify_problems(&cfg)
            .into_iter()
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

pub fn check(ctx: &Ctx, staged: bool) -> Result<i32> {
    let mut problems = problems(ctx)?;
    if staged {
        problems.extend(staged_problems(ctx));
    }
    for note in config_notes(ctx) {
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
