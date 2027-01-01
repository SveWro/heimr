use crate::areas::default_apps::{self, DefaultApps, SECTION};
use crate::areas::{Area, AreaKind};
use crate::commands::switched_off;
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::edit::{self, Setting, Unsetting};
use crate::handlers::{app_problem, Kind};
use crate::layers;
use crate::model::{Entry, EntryId, Val};
use crate::output::n;
use crate::projects::SINCE;
use crate::service_commands::needs_new_heimr;
use crate::state::State;
use crate::tomlutil;
use crate::ui::{self, Mark};
use anyhow::Result;
use serde::Serialize;
use toml_edit::DocumentMut;

pub fn typed(ctx: &Ctx, setting: &Setting) -> Result<(String, String)> {
    let (key, app) = (setting.key, setting.value.trim());
    let kind = Kind::parse(key).map_err(|why| ui::wrong_use(format!("{key:?} {why}")))?;
    if let Some(why) = app_problem(app) {
        return Err(ui::wrong_use(format!("{app:?} {why}")));
    }
    let nowhere = ctx
        .config
        .all_layers()
        .iter()
        .all(|(_, l)| l.default_apps.is_empty());
    if nowhere && !needs_new_heimr(ctx) {
        ui::note(&format!(
            "a heimr older than {SINCE} does not support [{SECTION}] and applies nothing until it is updated"
        ));
    }
    let found = default_apps::found_here(ctx, app);
    Ok((kind.to_string(), found.unwrap_or_else(|| app.to_string())))
}

pub fn written(ctx: &Ctx, area: &str, key: &str) -> Option<String> {
    let doc = (area == SECTION).then(|| ctx.load_doc().ok()).flatten()?;
    let there = |l| ctx.table(&doc, l).is_some_and(|t| holds(t, key));
    let layers = ctx.every_layer();
    if layers.iter().any(there) {
        return None;
    }
    let kind = Kind::parse(key).ok()?;
    let spelled = layers.iter().find_map(|l| {
        let keys = tomlutil::nested_ref(ctx.table(&doc, l)?, &[SECTION])?.iter();
        let mut keys = keys.map(|(k, _)| k.to_string());
        keys.find(|k| Kind::parse(k).is_ok_and(|other| other == kind))
    });
    Some(spelled.unwrap_or_else(|| kind.to_string()))
}

fn holds(t: &dyn toml_edit::TableLike, key: &str) -> bool {
    tomlutil::nested_ref(t, &[SECTION]).is_some_and(|t| t.contains_key(key))
}

pub fn set(ctx: &Ctx, state: &mut State, kind: &str, app: &str, to: Option<&str>) -> Result<i32> {
    edit::set(ctx, state, Setting::new(SECTION, kind, app), to)
}

pub fn unset(ctx: &Ctx, state: &mut State, kind: &str, to: Option<&str>) -> Result<i32> {
    let what = Unsetting {
        domain: SECTION,
        key: kind,
        host: false,
        app: None,
    };
    edit::unset_in(ctx, state, what, to)
}

#[derive(Serialize)]
struct JsonApp {
    id: String,
    name: Option<String>,
}

#[derive(Serialize)]
struct JsonKind {
    kind: String,
    layer: Option<String>,
    repo: Option<JsonApp>,
    mac: Option<JsonApp>,
    in_sync: Option<bool>,
    note: Option<String>,
}

fn app(v: &Option<Val>) -> Option<JsonApp> {
    match v {
        Some(Val::App { id, name }) => Some(JsonApp {
            id: ui::sanitize(id),
            name: name.as_deref().map(ui::sanitize),
        }),
        _ => None,
    }
}

fn row(ctx: &Ctx, doc: &DocumentMut, e: &Entry) -> JsonKind {
    let kind = e.id.to_string();
    let has = |l: &tomlutil::Layer| ctx.table(doc, l).is_some_and(|t| holds(t, &kind));
    let layer = layers::deciding(&ctx.chain(), &has).filter(|_| e.repo.is_some());
    let compared = e.repo.is_some() && e.unreadable.is_none();
    JsonKind {
        layer: layer.map(|l| l.label()),
        repo: app(&e.repo),
        mac: app(&e.mac),
        in_sync: compared.then(|| e.repo_canon() == e.mac_canon()),
        note: e.note.as_deref().map(ui::local),
        kind,
    }
}

pub fn list(ctx: &Ctx, json: bool) -> Result<i32> {
    let doc = ctx.load_doc()?;
    let reading = ui::Spinner::start("reading the default apps");
    let mut entries = default_apps::all_entries(ctx, &[Kind::Browser, Kind::Mail]);
    reading.stop();
    entries.sort_by_key(|e| (e.repo.is_none(), order(&e.id)));
    let rows: Vec<JsonKind> = entries.iter().map(|e| row(ctx, &doc, e)).collect();
    if json {
        ui::json(&serde_json::to_string_pretty(&rows)?);
        return Ok(0);
    }
    show(ctx, &rows);
    Ok(0)
}

fn order(id: &EntryId) -> (u8, String) {
    let text = id.to_string();
    let place = match text.as_str() {
        "browser" => 0,
        "mail" => 1,
        _ => 2,
    };
    (place, text)
}

fn cell(app: &Option<JsonApp>, none: &str) -> String {
    match app {
        Some(app) => match &app.name {
            Some(name) => format!("{name} ({})", app.id),
            None => app.id.clone(),
        },
        None => none.to_string(),
    }
}

fn show(ctx: &Ctx, rows: &[JsonKind]) {
    let off = switched_off(ctx, DefaultApps.kind());
    if let Some(off) = &off {
        ui::note(off);
    }
    let mut table = ui::Table::new(&["kind", "listed in", "repo", "this mac", "about"]).fit(4);
    for r in rows {
        let unread = r.repo.is_some() && r.in_sync.is_none();
        table.row(vec![
            r.kind.clone(),
            r.layer.clone().unwrap_or_else(|| "not in the repo".into()),
            cell(&r.repo, ""),
            cell(&r.mac, if unread { "left unchanged" } else { "no app" }),
            r.note.clone().unwrap_or_default(),
        ]);
    }
    ui::table(&table);
    let listed = rows.iter().filter(|r| r.repo.is_some()).count();
    if listed == 0 {
        ui::hint(
            "heimr default-app set <kind> <app>",
            "lists one, as in heimr default-app set .md TextEdit",
        );
        ui::done(
            Mark::Skip,
            &format!("{CONFIG_FILE} lists no default apps for this Mac."),
        );
        return;
    }
    let differ = rows.iter().filter(|r| r.in_sync == Some(false)).count();
    if differ > 0 && off.is_none() {
        ui::hint(
            &format!("heimr apply {} --all", AreaKind::DefaultApps),
            "applies the values of the repo to this Mac",
        );
    }
    let torn = rows
        .iter()
        .filter(|r| default_apps::is_torn(r.note.as_deref()));
    let torn = match torn.count() {
        0 => String::new(),
        torn => {
            format!(", {torn} left unchanged because the repo names different apps for one type")
        }
    };
    ui::done(
        Mark::Ok,
        &format!(
            "{} listed for this Mac, {differ} different here{torn}.",
            n(listed, "default app", "default apps")
        ),
    );
}
