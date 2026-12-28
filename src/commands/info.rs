use super::*;

pub fn config_info(ctx: &Ctx, state: &State) -> Result<i32> {
    let sources = crate::copies::sources(ctx)?;
    let mut rows = place_facts(ctx, state);
    rows.extend(content_facts(ctx));
    let own = sources.values().filter(|l| **l != Layer::Shared).count();
    rows.push((
        "files".to_string(),
        format!(
            "{} in {}{}",
            sources.len(),
            ctx.desired.files_dir,
            if own > 0 {
                format!(", {own} of them from this Mac's own layers")
            } else {
                String::new()
            }
        ),
    ));
    rows.push((
        "hook".to_string(),
        crate::hook::describe(ctx.sys, &ctx.repo, Some(ctx.state_path.clone())),
    ));
    let targets: Vec<String> = ctx
        .config
        .root
        .capture
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect();
    rows.push((
        "capture".to_string(),
        if targets.is_empty() {
            "writes where an entry is defined, new ones into shared".to_string()
        } else {
            targets.join(", ")
        },
    ));
    ui::facts(&rows);
    Ok(0)
}

fn or_none(v: Vec<&str>, none: &str) -> String {
    if v.is_empty() {
        none.to_string()
    } else {
        v.join(", ")
    }
}

fn named(rows: Vec<(&str, String)>) -> Vec<(String, String)> {
    rows.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

fn place_facts(ctx: &Ctx, state: &State) -> Vec<(String, String)> {
    let managed: Vec<&str> = AreaKind::ALL
        .into_iter()
        .filter(|a| ctx.is_managed(*a))
        .map(AreaKind::name)
        .collect();
    named(vec![
        ("repo", ui::tilde(&ctx.home, &ctx.repo)),
        ("config", ui::tilde(&ctx.home, &ctx.config_path())),
        ("machine", ctx.machine.clone()),
        (
            "profiles",
            or_none(ctx.profiles.iter().map(String::as_str).collect(), "none"),
        ),
        ("state", ui::tilde(&ctx.home, state.path())),
        ("remembered", n(state.len(), "entry", "entries")),
        ("areas", managed.join(", ")),
    ])
}

fn content_facts(ctx: &Ctx) -> Vec<(String, String)> {
    let d = &ctx.desired;
    named(vec![
        ("packages", package_counts(d)),
        (
            "services",
            format!(
                "{} of Homebrew, {}",
                d.services_brew.len(),
                n(d.services_agents.len(), "launch agent", "launch agents")
            ),
        ),
        ("default apps", n(d.default_apps.len(), "kind", "kinds")),
        ("defaults", defaults_counts(d)),
        (
            "apps",
            or_none(d.apps.keys().map(String::as_str).collect(), "none"),
        ),
        ("appearance", n(d.appearance.len(), "setting", "settings")),
        ("headless", n(d.headless.len(), "setting", "settings")),
        ("system", n(d.system.len(), "setting", "settings")),
        (
            "menubar",
            format!(
                "{} hidden, {} shown",
                d.hide_extras.len(),
                d.show_extras.len()
            ),
        ),
        (
            "terminal",
            d.terminal_plist
                .clone()
                .unwrap_or_else(|| "not managed".into()),
        ),
        (
            "wallpaper",
            d.wallpaper
                .as_ref()
                .map(|w| {
                    format!(
                        "{} {}",
                        w.source,
                        w.url.clone().or(w.path.clone()).unwrap_or_default()
                    )
                })
                .unwrap_or("not managed".into()),
        ),
        (
            "sudo",
            format!(
                "Touch ID {}",
                if d.sudo_touch_id {
                    "managed"
                } else {
                    "not managed"
                }
            ),
        ),
        ("dock", dock_counts(d)),
    ])
}

fn package_counts(d: &crate::config::Desired) -> String {
    format!(
        "{}, {}, {}, {} App Store, {} VS Code, {} cargo, {} go, {} npm, {} uv",
        n(d.taps.len(), "tap", "taps"),
        n(d.formulae.len(), "formula", "formulae"),
        n(d.casks.len(), "cask", "casks"),
        d.appstore.len(),
        d.vscode.len(),
        d.cargo.len(),
        d.go.len(),
        d.npm.len(),
        d.uv.len()
    )
}

fn defaults_counts(d: &crate::config::Desired) -> String {
    let keys: usize = d.defaults.values().map(|k| k.len()).sum();
    let resets: usize = [false, true]
        .into_iter()
        .flat_map(|host| d.resets(host).values())
        .map(Vec::len)
        .sum();
    format!(
        "{}, {}, {}, {}",
        n(keys, "key", "keys"),
        n(d.defaults.len(), "domain", "domains"),
        n(resets, "reset", "resets"),
        n(d.defaults_whole.len(), "whole domain", "whole domains")
    )
}

fn dock_counts(d: &crate::config::Desired) -> String {
    match &d.dock {
        Some(dock) => {
            let side = |s: &Option<Vec<String>>| match s {
                Some(l) => l.len().to_string(),
                None => "not managed".to_string(),
            };
            format!("{} left, {} right", side(&dock.left), side(&dock.right))
        }
        None => "not managed".to_string(),
    }
}

pub const STOPPED_WHEN_TOO_OLD: &str = "apply, undo, capture, prune, record, headless, sudo, files refresh, services start, services stop, services restart and services remove --stop";

pub fn too_old(ctx: &Ctx) -> Option<String> {
    let need = ctx.config.requires()?;
    let have = env!("CARGO_PKG_VERSION");
    let has = |version: &str| packages::older(version, need) != Some(true);
    (!has(have) && !has(crate::projects::SINCE))
        .then(|| format!("this repository needs heimr {need} or newer; this one is {have}"))
}
