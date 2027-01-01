use super::*;
use crate::areas::packages::PackageKind;
use crate::config::{cask_name, same_listed, tap_name, Config, MasSpec, RawLayer, RawPackages};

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
        let lowest = cfg.all_layers().remove(0).0;
        for (layer, p) in cfg.all_packages() {
            let here = listed(p, kind);
            let key = kind.list_key();
            for rest in here.iter().filter_map(|n| n.strip_prefix('-')) {
                if here.iter().any(|n| same_listed(kind, n, rest)) {
                    notes.push(format!(
                        "{layer}: {key} lists {rest} and -{rest}; the later of the two wins"
                    ));
                } else if layer == lowest {
                    let above = if layer == "shared" { "" } else { "shared, " };
                    notes.push(format!(
                        "{layer}: {key} -{rest} has no effect, because {layer} is the first layer; {above}a profile or a machine writes -{rest} to leave it out"
                    ));
                } else if !known.iter().any(|n| same_listed(kind, n, rest)) {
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
                if kind == PackageKind::Cargo && check::names_heimr(&name) {
                    continue;
                }
                let excluded = name.strip_prefix('-').and_then(|n| tool_version(kind, n));
                if let Some(bare) = excluded {
                    notes.push(format!(
                        "{layer}: {kind} {name} carries a version; heimr compares names, so the line leaves out only an entry with the same version. Write it as -{bare}"
                    ));
                } else if let Some(bare) = tool_version(kind, &name) {
                    notes.push(format!(
                        "{layer}: {kind} {name} carries a version; heimr compares names, so the entry never counts as installed, heimr apply offers it again each time, and the installed tool shows as not in the repo. List it as {bare}{}",
                        if kind == PackageKind::Cargo {
                            ""
                        } else {
                            ", unless heimr upgrade is meant to leave the installed version unchanged"
                        }
                    ));
                }
            }
        }
    }
    notes
}

fn files_dir_notes(cfg: &Config) -> Vec<String> {
    let shared = cfg.files_dir_along(&[crate::tomlutil::Layer::Shared]);
    cfg.all_layers()
        .into_iter()
        .filter(|(layer, _)| layer != "shared")
        .filter_map(|(layer, l)| {
            let dir = l.files.as_ref()?.dir.as_ref()?;
            let other = crate::copies::dir_problem(dir).is_none()
                && areas::norm_rel(dir) != shared;
            other.then(|| {
                format!(
                    "{layer}: files.dir {dir:?} moves the shared files as well; the Macs of this layer look for them in {dir} and not in {shared}, and what they add to shared reaches no other Mac. Set files.dir once, under [files]"
                )
            })
        })
        .collect()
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

fn app_with(cfg: &Config, layer: &str, domain: &str, key: &str) -> Option<String> {
    let layers = cfg.all_layers();
    let of_the_base = |l: &str| l == crate::base::LABEL;
    let named = |app: &str| {
        let mut all = layers.iter().filter_map(|(_, l)| l.apps.get(app));
        all.any(|a| same_domain(&a.domain, domain))
    };
    layers
        .iter()
        .filter(|(l, _)| of_the_base(l) == of_the_base(layer))
        .flat_map(|(_, l)| &l.apps)
        .filter(|(_, app)| app.values.contains_key(key))
        .find(|(name, app)| {
            if app.domain.is_empty() {
                named(name)
            } else {
                same_domain(&app.domain, domain)
            }
        })
        .map(|(name, _)| name.clone())
}

fn interval_notes(cfg: &Config) -> Option<String> {
    let interval = cfg.root.automation.interval.filter(|every| *every < 60)?;
    Some(format!(
        "[automation] interval = {interval} is below 60, and the agent runs every 60 seconds then"
    ))
}

fn both_lists_notes(layer: &str, l: &RawLayer) -> Vec<String> {
    let Some(m) = &l.menubar else {
        return Vec::new();
    };
    let both = m.hide_extras.iter().filter(|n| m.show_extras.contains(n));
    both.map(|name| {
        format!(
            "{layer}: menubar {name} is in both hide_extras and show_extras, so heimr shows it; keep it in one of the two"
        )
    })
    .collect()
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
            if let Some(app) = app_with(cfg, layer, domain, key) {
                notes.push(format!(
                    "{layer}: defaults {domain} {key} is also set under [apps.{app}.values]; keep it in one of the two places, or they can disagree"
                ));
            }
        }
    }
    notes
}

fn undone_reset_notes(cfg: &Config, layer: &str, l: &RawLayer) -> Vec<String> {
    let mut machines = cfg.managed_machines();
    if cfg.machine_names().is_empty() {
        machines.push(String::new());
    }
    let undoing = |domain: &str, key: &str| {
        machines.iter().find_map(|m| {
            let d = cfg.desired_for(m).ok()?;
            d.app_undoing_reset(domain, key).map(|a| a.name.clone())
        })
    };
    l.defaults_reset
        .iter()
        .flat_map(|(domain, keys)| keys.iter().map(move |key| (domain, key)))
        .filter(|(domain, key)| app_with(cfg, layer, domain, key).is_some())
        .filter_map(|(domain, key)| {
            let app = undoing(domain, key)?;
            Some(format!(
                "{layer}: defaults_reset {domain} {key} is also set under [apps.{app}.values]; keep it in one of the two places, or heimr apply deletes the key and writes it again in turn"
            ))
        })
        .collect()
}

fn undone_look_reset_notes(cfg: &Config, layer: &str, l: &RawLayer) -> Vec<String> {
    let mut machines = cfg.managed_machines();
    if cfg.machine_names().is_empty() {
        machines.push(String::new());
    }
    machines.retain(|m| cfg.chain_for(m).iter().any(|l| l.label() == layer));
    let undoing = |domain: &str, key: &str| {
        machines.iter().find_map(|m| {
            let d = cfg.desired_for(m).ok()?;
            crate::reset_look::undone_by(&d, domain, key)
        })
    };
    l.defaults_reset
        .iter()
        .flat_map(|(domain, keys)| keys.iter().map(move |key| (domain, key)))
        .filter_map(|(domain, key)| {
            let friendly = undoing(domain, key)?;
            Some(format!(
                "{layer}: defaults_reset {domain} {key} is the key behind [appearance] {friendly}; keep it in one of the two places, or heimr apply deletes the key and writes it again in turn"
            ))
        })
        .collect()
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
    let mut machines = cfg.managed_machines();
    if cfg.machine_names().is_empty() {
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
        for (domain, key) in single_keys(&d) {
            if let Some(area) = areas::area_writing(&d, domain, key) {
                notes.push(format!(
                    "{prefix}{domain} {key} is managed by [{area}] as well; keep it in one of the two places, or they can disagree"
                ));
            }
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

fn single_keys(d: &crate::config::Desired) -> impl Iterator<Item = (&str, &str)> {
    let values = d
        .defaults
        .iter()
        .filter(|((_, host), _)| !host)
        .flat_map(|((domain, _), keys)| keys.keys().map(|k| (domain.as_str(), k.as_str())));
    let resets = d
        .defaults_reset
        .iter()
        .flat_map(|(domain, keys)| keys.iter().map(|k| (domain.as_str(), k.as_str())));
    values.chain(resets)
}

pub(crate) const GLOBAL_NAMES: [&str; 3] = ["NSGlobalDomain", ".GlobalPreferences", "-g"];

fn global_alias(domain: &str) -> &str {
    if GLOBAL_NAMES.contains(&domain) {
        GLOBAL_NAMES[0]
    } else {
        domain
    }
}

pub(crate) fn same_domain(a: &str, b: &str) -> bool {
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

fn clash_notes(ctx: &Ctx) -> Vec<String> {
    let folders = crate::copies::layer_folders(ctx).unwrap_or_default();
    crate::copies::clashes(ctx, &folders).elsewhere
}

pub fn config_notes(ctx: &Ctx) -> Vec<String> {
    let cfg = &ctx.config;
    let mut notes = exclusion_notes(cfg);
    notes.extend(webhook_notes(cfg));
    notes.extend(appearance_notes(cfg));
    notes.extend(version_notes(cfg));
    notes.extend(tap_notes(ctx));
    notes.extend(files_dir_notes(cfg));
    notes.extend(crate::by_area::stray_notes(ctx));
    notes.extend(crate::copies::skipped_links(ctx));
    notes.extend(clash_notes(ctx));
    notes.extend(crate::secrets::upkeep::notes(ctx));
    notes.extend(interval_notes(cfg));
    for (layer, l) in cfg.all_layers() {
        notes.extend(both_lists_notes(&layer, l));
        notes.extend(doubled_notes(cfg, &layer, l));
        notes.extend(undone_reset_notes(cfg, &layer, l));
        notes.extend(undone_look_reset_notes(cfg, &layer, l));
    }
    notes
}
