use crate::by_hand::{app_key, bare, bundle_id};
use crate::commands::{safe_process, same_domain};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::output::shell_quote;
use crate::plistutil;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, PickItem};
use anyhow::{anyhow, Result};
use std::path::{Path, PathBuf};
use toml_edit::{DocumentMut, Item};

const FOLDERS: &str = "/Applications, ~/Applications or /System/Applications";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppSection {
    pub name: String,
    pub domain: String,
    pub process: Option<String>,
    pub from: Option<PathBuf>,
}

fn apps_named(ctx: &Ctx, name: &str) -> Vec<PathBuf> {
    let roots = [
        PathBuf::from("/Applications"),
        ctx.home.join("Applications"),
        PathBuf::from("/System/Applications"),
    ];
    let is_app = |path: &Path| path.extension().is_some_and(|e| e == "app");
    let children = |dir: &Path| ctx.sys.list_dir(dir).unwrap_or_default();
    let mut found = Vec::new();
    for child in roots.iter().flat_map(|root| children(root)) {
        if is_app(&child) {
            found.push(child);
        } else if ctx.sys.is_dir(&child) {
            found.extend(children(&child).into_iter().filter(|p| is_app(p)));
        }
    }
    found.retain(|path| app_key(&file_name(path)) == app_key(name));
    found.sort();
    found.dedup();
    found
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

fn process_of(ctx: &Ctx, app: &Path, name: &str) -> Option<String> {
    let bytes = ctx.sys.read(&app.join("Contents/Info.plist")).ok()??;
    plistutil::parse_dict(&bytes)
        .get("CFBundleExecutable")
        .and_then(|v| v.as_string())
        .filter(|process| *process != name && safe_process(process))
        .map(String::from)
}

fn section(ctx: &Ctx, app: &Path, domain: String) -> AppSection {
    let name = bare(&file_name(app));
    AppSection {
        process: process_of(ctx, app, &name),
        name,
        domain,
        from: Some(app.to_path_buf()),
    }
}

fn one_of(ctx: &Ctx, name: &str, found: Vec<AppSection>) -> Result<AppSection> {
    let mut apart: Vec<AppSection> = Vec::new();
    for app in found {
        if !apart.iter().any(|a| a.domain == app.domain) {
            apart.push(app);
        }
    }
    if apart.len() < 2 {
        return apart.pop().ok_or_else(|| {
            ui::wrong_use(format!(
                "heimr cannot read the identifier of {name}; name the domain of its settings with --domain, `defaults domains` lists them"
            ))
        });
    }
    let place = |app: &AppSection| match &app.from {
        Some(path) => ui::tilde(&ctx.home, path),
        None => app.name.clone(),
    };
    let items: Vec<PickItem> = apart
        .iter()
        .map(|app| PickItem {
            label: place(app),
            detail: app.domain.clone(),
        })
        .collect();
    let question = format!("Which {name} is meant?");
    if let Some(at) = ctx.sys.pick_one(&question, &items)? {
        return Ok(apart.swap_remove(at));
    }
    let ways: Vec<String> = apart
        .iter()
        .map(|app| format!("--domain {} for {}", shell_quote(&app.domain), place(app)))
        .collect();
    Err(ui::wrong_use(format!(
        "this Mac has several apps named {name}; pass {}",
        ways.join(" or ")
    )))
}

fn refuse_a_second_section(ctx: &Ctx, name: &str, domain: Option<&str>) -> Result<()> {
    let layers = ctx.config.all_layers();
    let mut sections = layers.iter().flat_map(|(_, layer)| &layer.apps);
    let known = sections.find(|(section, app)| {
        let named = app_key(section) == app_key(name);
        let same = |d: &str| !app.domain.is_empty() && same_domain(&app.domain, d);
        named || domain.is_some_and(same)
    });
    match known {
        Some((section, _)) => Err(ui::wrong_use(format!(
            "{CONFIG_FILE} already has this app under [apps.{}]; pass --app {}",
            toml_edit::Key::new(section.as_str()),
            shell_quote(section)
        ))),
        None => Ok(()),
    }
}

fn found(ctx: &Ctx, typed: &str, domain: Option<&str>) -> Result<AppSection> {
    let name = bare(typed);
    let usable = !name.is_empty() && !name.contains('/') && !name.chars().any(char::is_control);
    if !usable {
        return Err(ui::wrong_use(format!(
            "{typed:?} is not the name of an app; it is the name in the Finder, such as Stats"
        )));
    }
    let apps = apps_named(ctx, &name);
    let known: Vec<AppSection> = apps
        .iter()
        .filter_map(|app| Some(section(ctx, app, bundle_id(ctx, app)?)))
        .collect();
    let Some(domain) = domain else {
        if apps.is_empty() {
            return Err(ui::not_found(format!(
                "there is no [apps.{name}] section in {CONFIG_FILE}, and no app named {name} in {FOLDERS}; name the domain of its settings with --domain, `defaults domains` lists them"
            )));
        }
        return one_of(ctx, &name, known);
    };
    let there = known.into_iter().find(|app| app.domain == domain);
    let beside = || AppSection {
        name: name.clone(),
        domain: domain.to_string(),
        process: None,
        from: None,
    };
    Ok(match (there, apps.as_slice()) {
        (Some(app), _) => app,
        (None, [app]) => section(ctx, app, domain.to_string()),
        (None, _) => beside(),
    })
}

pub fn look_up(ctx: &Ctx, typed: &str, domain: Option<&str>) -> Result<AppSection> {
    refuse_a_second_section(ctx, typed, domain)?;
    let app = found(ctx, typed, domain)?;
    refuse_a_second_section(ctx, &app.name, Some(&app.domain))?;
    Ok(app)
}

fn names_a_domain(ctx: &Ctx, doc: &DocumentMut, layer: &Layer, app: &str) -> bool {
    let mut layers = match layer {
        Layer::Machine(m) => ctx.config.chain_for(m),
        _ => vec![Layer::Shared, layer.clone()],
    };
    layers.push(Layer::Base);
    layers.iter().any(|l| {
        ctx.table(doc, l)
            .and_then(|t| tomlutil::nested_ref(t, &["apps", app]))
            .and_then(|t| t.get("domain"))
            .and_then(Item::as_str)
            .is_some_and(|d| !d.is_empty())
    })
}

pub fn put_section(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    app: &AppSection,
) -> Result<bool> {
    if names_a_domain(ctx, doc, layer, &app.name) {
        return Ok(false);
    }
    let table = tomlutil::layer_table_mut(doc, layer, true)
        .and_then(|t| tomlutil::nested_mut(t, &["apps", &app.name], true))
        .ok_or_else(|| anyhow!("[apps.{}] is not a table", app.name))?;
    tomlutil::put(table, "domain", toml_edit::value(&app.domain));
    if let Some(process) = &app.process {
        if !table.contains_key("process") {
            tomlutil::put(table, "process", toml_edit::value(process));
        }
    }
    Ok(true)
}

pub fn tell(ctx: &Ctx, layer: &Layer, app: &AppSection) {
    let from = match &app.from {
        Some(path) => format!(", read from {}", ui::tilde(&ctx.home, path)),
        None => String::new(),
    };
    let process = match &app.process {
        Some(process) => format!(" and process = {process:?}"),
        None => String::new(),
    };
    ui::note(&format!(
        "{} now has [apps.{}] with domain = {:?}{process}{from}",
        layer.label(),
        toml_edit::Key::new(&app.name),
        app.domain
    ));
}
