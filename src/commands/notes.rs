use super::*;
use crate::areas::packages::PackageKind;
use crate::config::{cask_name, tap_name, Config, MasSpec, RawLayer, RawPackages};

fn listed(p: &RawPackages, kind: PackageKind) -> Vec<String> {
    match kind {
        PackageKind::Tap => p.taps.iter().map(|t| tap_name(t).to_string()).collect(),
        PackageKind::Formula => p.formulae.clone(),
        PackageKind::Cask => p.casks.iter().map(|c| cask_name(c).to_string()).collect(),
        PackageKind::Mas => p
            .appstore
            .iter()
            .map(|m| match m {
                MasSpec::Full { name, .. } => name.clone(),
                MasSpec::Remove(s) => s.clone(),
            })
            .collect(),
        PackageKind::Vscode => p.vscode.clone(),
        PackageKind::Cargo => p.cargo.clone(),
        PackageKind::Go => p.go.clone(),
        PackageKind::Npm => p.npm.clone(),
        PackageKind::Uv => p.uv.clone(),
    }
}

fn ids(p: &RawPackages) -> Vec<String> {
    p.appstore
        .iter()
        .filter_map(|m| match m {
            MasSpec::Full { id, .. } => Some(id.to_string()),
            MasSpec::Remove(_) => None,
        })
        .collect()
}

fn everywhere(cfg: &Config, kind: PackageKind) -> Vec<String> {
    let mut all = Vec::new();
    for (_, p) in cfg.all_packages() {
        all.extend(listed(p, kind).into_iter().filter(|n| !n.starts_with('-')));
        if kind == PackageKind::Mas {
            all.extend(ids(p));
        }
    }
    all
}

fn exclusion_notes(cfg: &Config) -> Vec<String> {
    let mut notes = Vec::new();
    for kind in PackageKind::ALL {
        let known = everywhere(cfg, kind);
        for (layer, p) in cfg.all_packages() {
            let here = listed(p, kind);
            let key = kind.list_key();
            for rest in here.iter().filter_map(|n| n.strip_prefix('-')) {
                if layer == "shared" {
                    notes.push(format!(
                        "shared: {key} -{rest} has no effect, because shared is the first layer; a profile or a machine writes -{rest} to leave it out"
                    ));
                } else if here.iter().any(|n| n == rest) {
                    notes.push(format!(
                        "{layer}: {key} lists {rest} and -{rest}; the later of the two wins"
                    ));
                } else if !known.iter().any(|n| n == rest) {
                    let near = known
                        .iter()
                        .find(|n| n.eq_ignore_ascii_case(rest))
                        .map(|n| format!(" (the repo lists {n}; names are case-sensitive)"))
                        .unwrap_or_default();
                    notes.push(format!(
                        "{layer}: {key} -{rest} excludes nothing, no layer lists {rest}{near}"
                    ));
                }
            }
        }
    }
    notes
}

pub fn tool_version(kind: PackageKind, name: &str) -> Option<&str> {
    let tool = matches!(
        kind,
        PackageKind::Cargo | PackageKind::Go | PackageKind::Npm | PackageKind::Uv
    );
    if !tool || name.is_empty() {
        return None;
    }
    let first = name.chars().next()?.len_utf8();
    let at = name[first..].find('@')? + first;
    Some(&name[..at])
}

fn version_notes(cfg: &Config) -> Vec<String> {
    let mut notes = Vec::new();
    for (layer, p) in cfg.all_packages() {
        for kind in PackageKind::ALL {
            for name in listed(p, kind) {
                if let Some(bare) = tool_version(kind, name.trim_start_matches('-')) {
                    notes.push(format!(
                        "{layer}: {kind} {name} carries a version; heimr compares names, so the entry never counts as installed and the installed tool shows as not in the repo. List it as {bare}"
                    ));
                }
            }
        }
    }
    notes
}

fn tap_notes(ctx: &Ctx) -> Vec<String> {
    let cfg = &ctx.config;
    let taps: Vec<String> = everywhere(cfg, PackageKind::Tap)
        .into_iter()
        .map(|t| t.to_lowercase())
        .collect();
    let own = ctx.tap.as_ref().map(|(t, _)| t.to_lowercase());
    let mut notes = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (layer, p) in cfg.all_packages() {
        for kind in [PackageKind::Formula, PackageKind::Cask] {
            for name in listed(p, kind) {
                let parts: Vec<&str> = name.trim_start_matches('-').split('/').collect();
                if parts.len() != 3 || name.starts_with('-') {
                    continue;
                }
                let tap = format!("{}/{}", parts[0], parts[1]).to_lowercase();
                if taps.contains(&tap) || own.as_ref() == Some(&tap) || !seen.insert(tap.clone()) {
                    continue;
                }
                notes.push(format!(
                    "{layer}: {kind} {name} comes from the tap {tap}, which no layer lists; on another Mac Homebrew fetches github.com/{}/homebrew-{} by itself. `heimr add {tap} --type tap` lists the tap",
                    parts[0], parts[1]
                ));
            }
        }
    }
    notes
}

fn global(domain: &str) -> bool {
    matches!(domain, "NSGlobalDomain" | ".GlobalPreferences" | "-g")
}

fn app_keys<'a>(cfg: &'a Config, domain: &str) -> Vec<(&'a String, &'a String)> {
    let mut found = Vec::new();
    for (_, l) in cfg.all_layers() {
        for (name, app) in &l.apps {
            let known = if app.domain.is_empty() {
                cfg.all_layers()
                    .into_iter()
                    .filter_map(|(_, x)| x.apps.get(name))
                    .any(|a| a.domain == domain)
            } else {
                app.domain == domain
            };
            if known {
                found.extend(app.values.keys().map(|k| (name, k)));
            }
        }
    }
    found
}

fn doubled_notes(cfg: &Config, layer: &str, l: &RawLayer) -> Vec<String> {
    let mut notes = Vec::new();
    for (domain, keys) in &l.defaults {
        for key in keys.keys() {
            let friendly = areas::appearance::KEYS
                .iter()
                .find(|(_, k)| global(domain) && k == key)
                .map(|(f, _)| *f);
            if let Some(friendly) = friendly {
                notes.push(format!(
                    "{layer}: defaults {domain} {key} is the key behind [appearance] {friendly}; keep it in one of the two places, or they can disagree"
                ));
            }
            if let Some((app, _)) = app_keys(cfg, domain).into_iter().find(|(_, k)| *k == key) {
                notes.push(format!(
                    "{layer}: defaults {domain} {key} is also set under [apps.{app}.values]; keep it in one of the two places, or they can disagree"
                ));
            }
        }
    }
    notes
}

fn webhook_notes(cfg: &Config) -> Vec<String> {
    let hosts = [
        "hooks.slack.com/services/",
        "discord.com/api/webhooks/",
        "api.telegram.org/bot",
    ];
    cfg.root
        .automation
        .notify
        .iter()
        .filter(|(_, url)| hosts.iter().any(|h| url.contains(h)))
        .map(|(kind, _)| {
            format!(
                "[automation.notify] {kind} is an address that works like a password; everyone who can read the repository can post there"
            )
        })
        .collect()
}

fn appearance_notes(cfg: &Config) -> Vec<String> {
    let on = |v: Option<&toml::Value>| v.and_then(toml::Value::as_bool) == Some(true);
    let mut machines = cfg.machine_names();
    if machines.is_empty() {
        machines.push(String::new());
    }
    let mut notes = Vec::new();
    for m in machines {
        let Ok(d) = cfg.desired_for(&m) else {
            continue;
        };
        let prefix = if m.is_empty() {
            String::new()
        } else {
            format!("machine {m}: ")
        };
        let dark = d.appearance.get("dark").and_then(toml::Value::as_bool);
        if let (Some(dark), true) = (dark, on(d.appearance.get("auto_switch"))) {
            notes.push(format!(
                "{prefix}[appearance] sets dark = {dark} and auto_switch = true; macOS then switches by the time of day, and heimr sets it back to {} with every apply. Keep one of the two",
                if dark { "dark" } else { "light" }
            ));
        }
        for domain in d.defaults_whole.keys() {
            let also = writers_of(&d, domain);
            if !also.is_empty() {
                notes.push(format!(
                    "{prefix}{domain} has a whole file under [defaults_whole] and also {}; the two write the same domain, so one undoes the other with every apply. Keep one of them",
                    also.join(" and ")
                ));
            }
        }
    }
    notes
}

fn global_alias(domain: &str) -> &str {
    match domain {
        ".GlobalPreferences" | "-g" => "NSGlobalDomain",
        other => other,
    }
}

fn same_domain(a: &str, b: &str) -> bool {
    global_alias(a) == global_alias(b)
}

fn writers_of(d: &crate::config::Desired, domain: &str) -> Vec<String> {
    let mut also: Vec<String> = Vec::new();
    if d.defaults
        .keys()
        .any(|(dm, host)| !host && same_domain(dm, domain))
    {
        also.push("values under [defaults]".into());
    }
    if d.defaults_reset.keys().any(|dm| same_domain(dm, domain)) {
        also.push("keys under [defaults_reset]".into());
    }
    also.extend(
        d.apps
            .values()
            .filter(|a| same_domain(&a.domain, domain) && !a.values.is_empty())
            .map(|a| format!("values under [apps.{}]", a.name)),
    );
    let areas = [
        ("NSGlobalDomain", !d.appearance.is_empty(), "[appearance]"),
        ("com.apple.dock", d.dock.is_some(), "[dock]"),
        (
            crate::areas::menubar::DOMAIN,
            !d.hide_extras.is_empty() || !d.show_extras.is_empty(),
            "[menubar]",
        ),
        (
            crate::areas::terminal::DOMAIN,
            d.terminal_plist.is_some(),
            "[terminal]",
        ),
    ];
    for (dm, used, name) in areas {
        if used && same_domain(dm, domain) {
            also.push(name.into());
        }
    }
    also
}

pub fn config_notes(ctx: &Ctx) -> Vec<String> {
    let cfg = &ctx.config;
    let mut notes = exclusion_notes(cfg);
    notes.extend(webhook_notes(cfg));
    notes.extend(appearance_notes(cfg));
    notes.extend(version_notes(cfg));
    notes.extend(tap_notes(ctx));
    for (layer, l) in cfg.all_layers() {
        notes.extend(doubled_notes(cfg, &layer, l));
    }
    notes
}
