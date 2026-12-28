use super::*;
use crate::agent::listing;
use crate::areas::packages::PackageKind;
use crate::model::Versions;
use crate::newer::{self, Found, Newest, Package, Wanted};
use crate::system::System;

pub(super) struct Reason {
    pub(super) why: String,
    pub(super) asked: bool,
}

pub(super) type Kept = HashMap<String, Reason>;

pub(super) fn tool_kind(r: &Row) -> Option<PackageKind> {
    let (kind, _) = r.entry.id.package()?;
    newer::KINDS.contains(&kind).then_some(kind)
}

fn may_be_here(r: &Row) -> bool {
    r.entry.mac.is_some() || super::unreadable(r)
}

pub(super) fn wanted_tools(ctx: &Ctx, rows: &[Row], names: &[String]) -> Wanted {
    let here = |r: &&Row| may_be_here(r);
    let names_kind = |name: &String, kind: PackageKind| {
        let source = name.trim().split('/').next().unwrap_or_default();
        PackageKind::parse(source) == Some(kind)
    };
    let kinds = newer::KINDS
        .into_iter()
        .filter(|kind| {
            (ctx.is_managed(AreaKind::Packages) && names.is_empty())
                || names.iter().any(|n| names_kind(n, *kind))
                || rows
                    .iter()
                    .filter(here)
                    .any(|r| tool_kind(r) == Some(*kind))
        })
        .collect();
    let names = rows
        .iter()
        .filter(here)
        .filter_map(|r| Some((tool_kind(r)?, r.entry.id.package()?.1.to_string())))
        .collect();
    Wanted { kinds, names }
}

pub(super) fn looks(r: &Row) -> bool {
    let unknown = |v: &Versions| v.available.is_empty() && !v.held;
    tool_kind(r).is_some() && r.entry.versions.as_ref().is_some_and(unknown)
}

pub(super) fn installed_of(r: &Row) -> &str {
    r.entry.versions.as_ref().map_or("", |v| &v.installed)
}

fn tool_of(sys: &dyn System, kind: PackageKind) -> runner::Tool {
    match kind {
        PackageKind::Go => runner::Tool::Go,
        PackageKind::Npm => runner::Tool::Npm,
        PackageKind::Uv => runner::Tool::Uv,
        _ => runner::Tool::Editor(newer::editor_name(packages::editor(sys))),
    }
}

pub(super) fn source_name(r: &Row) -> Option<&'static str> {
    Some(match tool_kind(r)? {
        PackageKind::Go => "go",
        PackageKind::Npm => "npm",
        PackageKind::Uv => "uv",
        _ => "the editor",
    })
}

pub(super) fn install_command(ctx: &Ctx, r: &Row) -> Option<String> {
    let (kind, name) = r.entry.id.package()?;
    let quoted = crate::output::shell_quote(name);
    Some(match kind {
        PackageKind::Go => format!("go install {quoted}@latest"),
        PackageKind::Npm => format!("npm install -g {quoted}"),
        PackageKind::Uv => format!("uv tool install {quoted}"),
        PackageKind::Vscode => {
            format!("{} --install-extension {quoted}", packages::editor(ctx.sys))
        }
        _ => return None,
    })
}

enum Answer {
    Versions(Versions),
    Keeps(String),
    Refused(String),
    Silent(String),
}

fn answer(kind: PackageKind, fixed: bool, found: Option<&(Package, Newest)>) -> Answer {
    let pinned = || Answer::Keeps("the repo asks for a certain version".into());
    let Some((p, newest)) = found else {
        if fixed {
            return pinned();
        }
        return Answer::Silent("it did not list what is installed".into());
    };
    if let Some(why) = &p.keeps {
        return Answer::Keeps(why.clone());
    }
    let versions = |available: &str, outdated: bool| {
        Answer::Versions(Versions {
            installed: p.version.clone(),
            available: available.to_string(),
            outdated,
            held: fixed || p.exact(),
            ..Default::default()
        })
    };
    match newest {
        Newest::Kept(_) if fixed => pinned(),
        Newest::Kept(why) => Answer::Refused(why.clone()),
        Newest::Missing => Answer::Refused("go finds no published version of it".into()),
        Newest::Silent(_) | Newest::Unknown if fixed => pinned(),
        Newest::Silent(_) | Newest::Unknown if p.exact() => Answer::Keeps(format!(
            "uv pins it to {}",
            p.limits.trim_start_matches('=')
        )),
        Newest::Silent(why) => Answer::Silent(why.clone()),
        Newest::Unknown => versions("", false),
        Newest::Version(v) => versions(v, newer::outdated(kind, &p.version, v)),
    }
}

pub(super) fn add_tools(ctx: &Ctx, rows: &mut [Row], found: &Found) -> (Vec<String>, Kept) {
    let mut silent: BTreeMap<(PackageKind, String), Vec<String>> = BTreeMap::new();
    let (mut unchecked, mut kept) = (Vec::new(), Kept::new());
    for r in rows.iter_mut() {
        let Some(kind) = tool_kind(r).filter(|_| may_be_here(r)) else {
            continue;
        };
        let name = r.entry.id.package_of(kind).unwrap_or_default();
        let fixed = packages::fixed_version(&ctx.desired, kind, name).is_some();
        let id = r.entry.id.to_string();
        let answered = match found.unread.get(&kind) {
            Some(why) => Answer::Silent(why.clone()),
            None => answer(kind, fixed, found.package(kind, name)),
        };
        let asked = matches!(answered, Answer::Refused(_));
        match answered {
            Answer::Versions(v) => r.entry.versions = Some(v),
            Answer::Keeps(why) | Answer::Refused(why) => {
                kept.insert(id, Reason { why, asked });
            }
            Answer::Silent(why) => {
                silent.entry((kind, why)).or_default().push(shown_name(r));
                unchecked.push(id);
            }
        }
    }
    for ((kind, why), names) in &silent {
        ui::warn(&format!(
            "{} did not answer, so these are left out: {} ({why})",
            tool_of(ctx.sys, *kind).name(),
            listing(names),
        ));
    }
    for (kind, why) in &found.unread {
        if !silent.keys().any(|(k, _)| k == kind) {
            let tool = tool_of(ctx.sys, *kind).name();
            ui::warn(&format!(
                "{tool} did not answer, so its packages are left out ({why})"
            ));
            unchecked.push(kind.to_string());
        }
    }
    (unchecked, kept)
}

pub(super) fn kept_lines<'a>(rows: impl Iterator<Item = &'a Row>, kept: &Kept) -> Vec<String> {
    let mut reasons: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for r in rows {
        if let Some(reason) = kept.get(&r.entry.id.to_string()) {
            reasons.entry(&reason.why).or_default().push(shown_name(r));
        }
    }
    let line = |(why, names): (&str, Vec<String>)| match names.as_slice() {
        [one] => format!("left as it is: {one}; {why}"),
        _ => format!("left as they are: {} (for each: {why})", listing(&names)),
    };
    reasons.into_iter().map(line).collect()
}

pub(super) fn unchecked_amount<'a>(ids: impl IntoIterator<Item = &'a String>) -> String {
    let (sources, single): (Vec<&String>, Vec<&String>) =
        ids.into_iter().partition(|id| is_source(id));
    let mut parts: Vec<String> = sources.into_iter().cloned().collect();
    parts.sort();
    if !single.is_empty() {
        parts.insert(0, n(single.len(), "package", "packages"));
    }
    match parts.split_last() {
        Some((last, first)) if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => parts.concat(),
    }
}

pub(super) fn is_source(id: &str) -> bool {
    newer::KINDS.iter().any(|kind| kind.to_string() == id)
}

fn by_tool<'a>(rows: &[&'a Row]) -> BTreeMap<PackageKind, Vec<&'a Row>> {
    let mut all: BTreeMap<PackageKind, Vec<&Row>> = BTreeMap::new();
    for r in rows {
        if let Some(kind) = tool_kind(r) {
            all.entry(kind).or_default().push(r);
        }
    }
    all
}

pub(super) fn unknown_notes(ctx: &Ctx, looked: &[&Row], what: &str) {
    for (kind, rows) in by_tool(looked) {
        let names: Vec<String> = rows.iter().map(|r| shown_name(r)).collect();
        ui::note(&format!(
            "{} does not say beforehand whether there is a newer version; {what}: {}",
            tool_of(ctx.sys, kind).name(),
            listing(&names)
        ));
    }
}

fn planned<'a>(
    kind: PackageKind,
    rows: &[&'a Row],
    found: &'a Found,
) -> Vec<(&'a Row, &'a Package)> {
    rows.iter()
        .copied()
        .filter_map(|r| {
            let name = r.entry.id.package_of(kind)?;
            found.package(kind, name).map(|(p, _)| (r, p))
        })
        .collect()
}

fn takes_all(ctx: &Ctx, chosen: usize, found: &Found) -> bool {
    chosen > 0
        && chosen == found.of(PackageKind::Vscode).len()
        && ctx
            .sys
            .run_timeout(packages::editor(ctx.sys), &["--help"], 20)
            .is_ok_and(|o| o.stdout_str().contains(UPDATE_ALL))
}

const UPDATE_ALL: &str = "--update-extensions";

pub(super) fn leave_previews(ctx: &Ctx, looked: &mut Vec<&Row>, found: &Found) {
    let chosen = planned(PackageKind::Vscode, looked, found);
    let previews: Vec<&Row> = chosen
        .iter()
        .filter(|(_, p)| p.follows_previews)
        .map(|(r, _)| *r)
        .collect();
    if previews.is_empty() || takes_all(ctx, chosen.len(), found) {
        return;
    }
    looked.retain(|r| !previews.iter().any(|p| p.entry.id == r.entry.id));
    let names: Vec<String> = previews.iter().map(|r| shown_name(r)).collect();
    ui::note(&format!(
        "left as they are: {}; alone, an extension that follows pre-releases may fall back to the stable version, so {} updates it only together with all others",
        listing(&names),
        tool_of(ctx.sys, PackageKind::Vscode).name()
    ));
}

fn step_args(kind: PackageKind, p: &Package, target: &str) -> Vec<String> {
    let words = |all: &[&str]| -> Vec<String> { all.iter().map(|w| w.to_string()).collect() };
    match kind {
        PackageKind::Go => {
            let mut args = words(&["install", "-C", "/"]);
            if !p.tags.is_empty() {
                args.push(format!("-tags={}", p.tags));
            }
            args.push(format!("{}@{target}", p.name));
            args
        }
        PackageKind::Npm => {
            let quiet = ["--no-fund", "--no-audit", "--no-update-notifier"];
            let mut args = words(&["install", "-g"]);
            args.extend(words(&quiet));
            args.push(format!("{}@{target}", p.name));
            args
        }
        PackageKind::Uv => words(&["tool", "upgrade", &p.name]),
        _ => words(&["--install-extension", &p.name, "--force"]),
    }
}

type ToolRun = (Vec<String>, Vec<runner::Item>, runner::Outcome);

pub(super) fn run_tools(ctx: &Ctx, rows: &[&Row], found: &Found) -> Vec<ToolRun> {
    let mut runs = Vec::new();
    for kind in newer::KINDS {
        let chosen = planned(kind, rows, found);
        if !chosen.is_empty() {
            runs.push(run_kind(ctx, kind, &chosen, found));
        }
    }
    runs
}

fn run_kind(ctx: &Ctx, kind: PackageKind, chosen: &[(&Row, &Package)], found: &Found) -> ToolRun {
    let items: Vec<runner::Item> = chosen
        .iter()
        .map(|(r, p)| runner::Item::new(&p.name, &shown_name(r), &available_of(r)))
        .collect();
    let steps = if kind == PackageKind::Vscode && takes_all(ctx, chosen.len(), found) {
        vec![runner::Step {
            args: vec![UPDATE_ALL.into()],
            items: 0..items.len(),
        }]
    } else {
        chosen
            .iter()
            .enumerate()
            .map(|(i, (r, p))| {
                let target = r.entry.versions.as_ref().map_or("", |v| &v.available);
                runner::Step {
                    args: step_args(kind, p, target),
                    items: i..i + 1,
                }
            })
            .collect()
    };
    let (cmd, title) = match kind {
        PackageKind::Go => ("go", "Go"),
        PackageKind::Npm => ("npm", "npm"),
        PackageKind::Uv => ("uv", "uv"),
        _ => (packages::editor(ctx.sys), "Extensions"),
    };
    let env = newer::quiet_env(cmd);
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    let job = runner::Job {
        tag: "upgrade",
        title,
        tool: tool_of(ctx.sys, kind),
        cmd,
        args: &[],
        env: &env,
        items: &items,
        keep_root: false,
    };
    let outcome = runner::run_steps(ctx, &job, &steps);
    let ids = chosen.iter().map(|(r, _)| r.entry.id.to_string()).collect();
    (ids, items, outcome)
}
