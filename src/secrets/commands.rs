use crate::areas::{files, Area, AreaKind};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::model::{Entry, EntryId, Val};
use crate::output::n;
use crate::secrets::seen::Seen;
use crate::secrets::template::{Reference, Template, OPEN};
use crate::state::State;
use crate::tomlutil::{self, Layer};
use crate::ui::{self, Mark};
use anyhow::{anyhow, bail, Result};
use toml_edit::{Array, DocumentMut, Item, Value};

pub const NEEDS: &str = "0.4.0";

pub fn references(
    ctx: &Ctx,
    rel: &str,
    given: &[String],
    mode: Option<&str>,
) -> Result<Vec<Reference>> {
    let parsed = |text: &String| {
        Reference::parse(text).map_err(|why| ui::wrong_use(format!("--secret: {why}")))
    };
    let added: Vec<Reference> = given.iter().map(parsed).collect::<Result<_>>()?;
    let open = |m: &&str| files::parse_mode(m).is_some_and(|p| p & 0o077 != 0);
    let private = !added.is_empty() || super::listed(ctx, rel);
    match mode.filter(open).filter(|_| private) {
        Some(m) => Err(ui::wrong_use(format!(
            "--mode {m} lets others read the file, and a file with references may be read only by its owner; use 600, or leave --mode out"
        ))),
        None => Ok(added),
    }
}

fn plain_text(ctx: &Ctx, rel: &str, data: &[u8]) -> Result<()> {
    if super::listed(ctx, rel) {
        return Err(ui::wrong_use(format!(
            "--plain is for a file without references, and files.secrets lists {rel} for this Mac; remove it from that list first, or put \"-{rel}\" into the files.secrets of {} if only this Mac stores it plain",
            Layer::Machine(ctx.machine.clone()).label()
        )));
    }
    let text = String::from_utf8_lossy(data);
    let seen = Seen::open(ctx);
    if let Some(why) = seen.trouble() {
        bail!("~/{rel}: {why}; nothing was added");
    }
    let there = |name: &String| {
        let reference = Reference::parse(name).ok();
        let value = reference.and_then(|r| super::reader::read(ctx, &r).ok());
        value.is_some_and(|v| text.contains(v.text()))
    };
    let asked = || {
        let names = seen.names(rel).into_iter();
        names.filter(|_| super::person(ctx)).find(there)
    };
    match seen.left_in(rel, &[&text], &[]).or_else(asked) {
        Some(name) => bail!(
            "~/{rel} still has a value of {name}, so nothing was added; remove it from the file first, or {}",
            super::if_no_secret(std::slice::from_ref(&name))
        ),
        None => super::refuse_values_of_others(ctx, rel, data)
            .map_err(|why| anyhow!("~/{rel} {why}; nothing was added")),
    }
}

pub fn copy_for(
    ctx: &Ctx,
    rel: &str,
    data: &[u8],
    (wish, plain): (super::Wish, bool),
) -> Result<Option<super::Stored>> {
    if plain {
        return plain_text(ctx, rel, data).map(|()| None);
    }
    let listed = super::listed(ctx, rel);
    if !listed && wish.added.is_empty() {
        return super::refuse_unlisted(ctx, rel, data)
            .map(|()| None)
            .map_err(|why| anyhow!("~/{rel}: {why}; nothing was added"));
    }
    let copy = crate::copies::deciding(ctx, rel)
        .filter(|c| listed && c.link.is_none())
        .map(|c| ctx.sys.read(&c.path))
        .transpose()?
        .flatten();
    super::stored(ctx, rel, data, copy.as_deref(), wish)
        .map(Some)
        .map_err(|why| anyhow!("~/{rel}: {why}; nothing was added"))
}

pub fn list_in(doc: &mut DocumentMut, layer: &Layer, rel: &str) -> Result<()> {
    let table = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    tomlutil::remove_from_array(table, &["files"], "secrets", &format!("-{rel}"));
    let table = tomlutil::nested_mut(table, &["files"], true)
        .ok_or_else(|| anyhow!("[files] is not a table"))?;
    let list = table
        .entry("secrets")
        .or_insert(Item::Value(Value::Array(Array::new())))
        .as_array_mut()
        .ok_or_else(|| anyhow!("files.secrets is not a list"))?;
    if !tomlutil::array_contains(list, rel) {
        tomlutil::insert_sorted(list, Value::from(rel));
    }
    Ok(())
}

pub fn new_enough(held: Option<&str>) -> bool {
    held.is_some_and(|v| crate::areas::packages::older(v, NEEDS) == Some(false))
}

pub fn raise_for_login(doc: &mut DocumentMut, rel: &str, data: &[u8]) -> Result<Option<String>> {
    let raised = files::login_in_a_variable(rel, data) && raise_requires(doc)?;
    Ok(raised.then(|| {
        format!(
            "{CONFIG_FILE} now contains requires = \"{NEEDS}\", because an older heimr takes the variable or command in ~/{rel} for a login and refuses the file"
        )
    }))
}

pub fn raise_requires(doc: &mut DocumentMut) -> Result<bool> {
    let held = doc
        .get("heimr")
        .and_then(|h| h.get("requires"))
        .and_then(Item::as_str);
    if new_enough(held) {
        return Ok(false);
    }
    let table = tomlutil::nested_mut(doc.as_table_mut(), &["heimr"], true)
        .ok_or_else(|| anyhow!("[heimr] is not a table"))?;
    tomlutil::put(table, "requires", toml_edit::value(NEEDS));
    Ok(true)
}

pub fn raise_for_values<'v>(
    doc: &mut DocumentMut,
    mut written: impl Iterator<Item = &'v plist::Value>,
) -> Result<Option<String>> {
    let raised = written.any(crate::values::needs_newer_heimr) && raise_requires(doc)?;
    Ok(raised.then(|| {
        format!(
            "{CONFIG_FILE} now contains requires = \"{NEEDS}\", because an older heimr cannot read dates and binary data"
        )
    }))
}

pub fn declare(
    ctx: &Ctx,
    doc: &mut DocumentMut,
    layer: &Layer,
    rel: &str,
) -> Result<Option<String>> {
    let along = ctx.rank(layer).is_some();
    if !super::listing_reaches(ctx, layer, rel) {
        list_in(doc, layer, rel)?;
    }
    let after = ctx.with_config(ctx.config.beside(&doc.to_string())?)?;
    if along && !super::listed(&after, rel) {
        bail!("a layer above {} removes {rel} from files.secrets with \"-{rel}\", so nothing was added; remove that line first", layer.label());
    }
    Ok(raise_requires(doc)?.then(|| {
        format!(
            "{CONFIG_FILE} now contains requires = \"{NEEDS}\", because an older heimr would write the references into the file as they stand"
        )
    }))
}

pub fn forget_listing(ctx: &Ctx, doc: &mut DocumentMut, rel: &str, removed: &Layer) {
    let lists = |l: &Layer| {
        let table = ctx.table(doc, l);
        let files = table.and_then(|t| tomlutil::nested_ref(t, &["files"]));
        files.is_some_and(|f| f.contains_key("secrets"))
    };
    if !ctx.every_layer().iter().any(lists) {
        return;
    }
    let folders = crate::copies::layer_folders(ctx).unwrap_or_default();
    let copies = folders.iter().map(|f| ctx.repo.join(&f.rel).join(rel));
    let held = copies.filter(|at| ctx.sys.exists(at));
    let read = |at: std::path::PathBuf| ctx.sys.read(&at).ok().flatten();
    let Some(left) = held.map(read).collect::<Option<Vec<Vec<u8>>>>() else {
        return;
    };
    let marked = |b: &Vec<u8>| b.windows(OPEN.len()).any(|w| w == OPEN.as_bytes());
    let referring = left.iter().any(marked);
    for layer in ctx.every_layer() {
        let Some(table) = tomlutil::layer_table_mut(doc, &layer, false) else {
            continue;
        };
        let own = left.is_empty() || layer == *removed;
        if own && !referring {
            tomlutil::remove_from_array(table, &["files"], "secrets", rel);
        }
        if own && (referring || left.is_empty()) {
            tomlutil::remove_from_array(table, &["files"], "secrets", &format!("-{rel}"));
        }
    }
}

enum Outcome {
    Written,
    Current,
    Left(String),
}

fn other_references(ctx: &Ctx, rel: &str, copy: &[u8]) -> bool {
    let mac = ctx.sys.read(&ctx.home.join(rel)).ok().flatten();
    let template = Template::of(copy).ok().filter(Template::has_references);
    mac.is_some_and(|mac| {
        template.is_some_and(|t| t.matches(&mac)) && !super::edited_beside(ctx, rel, (copy, &mac))
    })
}

fn refreshed(ctx: &Ctx, e: &Entry, rel: &str) -> Outcome {
    if e.unreadable.is_some() {
        let why = e.note.clone();
        return Outcome::Left(why.unwrap_or_else(|| files::UNREADABLE.into()));
    }
    let file = files::quoted_home(&e.label);
    let content = |v: &Option<Val>| match v {
        Some(Val::Hash(h)) => h.split(' ').next().map(String::from),
        _ => None,
    };
    let data = crate::copies::deciding(ctx, rel)
        .and_then(|c| Some((ctx.sys.read(&c.path).ok()??, ctx.sys.mode_of(&c.path))));
    let Some((copy, mode)) = data else {
        return Outcome::Left("missing from the repository".into());
    };
    let unfilled = || {
        let mac = ctx.sys.read(&ctx.home.join(rel)).ok().flatten();
        mac.as_ref() == Some(&copy)
    };
    if e.mac.is_none() {
        return Outcome::Left(format!(
            "missing on this Mac; `heimr apply files {file}` writes it"
        ));
    }
    if other_references(ctx, rel, &copy) && content(&e.mac) != content(&e.repo) {
        return Outcome::Left(format!(
            "the copy in the repository has other references than the ones heimr filled in here; `heimr apply files {file}` writes the file with them"
        ));
    }
    if content(&e.mac) != content(&e.repo) && !unfilled() {
        return Outcome::Left(format!(
            "its text differs from the copy in the repository; `heimr diff files {file}` shows where, and nothing was written"
        ));
    }
    if let Some(linked) = crate::links::over(ctx, rel) {
        return Outcome::Left(format!(
            "it is a link to {}; `heimr apply files {file}` puts a file with the values in its place",
            linked.leads
        ));
    }
    if let Some(link) = crate::copies::mac_link(ctx, rel) {
        return Outcome::Left(format!(
            "{} is a symbolic link, and heimr does not write through it",
            link.display()
        ));
    }
    if let Some(name) = super::text_beside(ctx, rel, &copy) {
        return Outcome::Left(format!(
            "there is more text next to the value of {name} on its line than in the copy in the repository, and nothing was written; move that text to a line of its own, or delete the file here and let `heimr apply files {file}` write it again"
        ));
    }
    match super::write(ctx, rel, &copy, mode.is_some_and(|m| m & 0o111 != 0)) {
        Ok(true) => Outcome::Written,
        Ok(false) => Outcome::Current,
        Err(why) => Outcome::Left(why),
    }
}

fn wanted(ctx: &Ctx, given: &[String]) -> Result<Vec<String>> {
    let sources = crate::copies::sources(ctx)?;
    let has = |rel: &String| sources.contains_key(rel) && super::listed(ctx, rel);
    if given.is_empty() {
        return Ok(sources.keys().filter(|rel| has(rel)).cloned().collect());
    }
    let mut out: Vec<String> = Vec::new();
    for path in given {
        let (_, rel) = crate::edit::home_rel(ctx, path)?;
        if !has(&rel) {
            return Err(ui::not_found(format!(
                "~/{rel} is not a file with references that heimr manages on this Mac"
            )));
        }
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    Ok(out)
}

fn no_person() -> ui::Failure {
    ui::Failure {
        what: "Nothing written".into(),
        why: vec![
            "heimr reads the values of references only while a user is at the terminal".into(),
        ],
        commands: vec!["heimr files refresh".into()],
    }
}

pub fn refresh(ctx: &Ctx, state: &mut State, given: &[String]) -> Result<i32> {
    Seen::start_after_putting_aside(ctx);
    if let Some(off) = crate::commands::switched_off(ctx, AreaKind::Files) {
        ui::done(Mark::Skip, &off);
        return Ok(0);
    }
    let wanted = wanted(ctx, given)?;
    if wanted.is_empty() {
        ui::done(Mark::Skip, "No file on this Mac has references.");
        return Ok(0);
    }
    if !super::person(ctx) {
        ui::failure(&no_person());
        return Ok(2);
    }
    let (mut written, mut current, mut left) = (0, 0, 0);
    for e in files::Files.entries(ctx)? {
        let EntryId::File(rel) = &e.id else {
            continue;
        };
        if !wanted.contains(rel) {
            continue;
        }
        match refreshed(ctx, &e, rel) {
            Outcome::Written => written += 1,
            Outcome::Current => current += 1,
            Outcome::Left(why) => {
                left += 1;
                ui::note(&format!("{}: {why}", e.label));
                continue;
            }
        }
        crate::commands::settle_entry(ctx, state, &e.id)?;
    }
    state.save(ctx.sys)?;
    let mut parts = vec![format!("{} written again", n(written, "file", "files"))];
    if current > 0 {
        parts.push(format!("{current} already current"));
    }
    if left > 0 {
        parts.push(format!("{left} left out, the notes above show the reason"));
    }
    let mark = if left > 0 { Mark::Warn } else { Mark::Ok };
    ui::done(mark, &format!("{}.", parts.join(", ")));
    Ok(i32::from(left > 0))
}
