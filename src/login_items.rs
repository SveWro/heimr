use crate::output::n;
use crate::runner::{ask_password, SUDO};
use crate::system::System;
use crate::ui::{self, Mark};
use anyhow::Result;
use serde::Serialize;
use std::collections::{HashMap, HashSet};

pub const PLACE: &str = "System Settings, General, Login Items & Extensions";

const SFLTOOL: &str = "/usr/bin/sfltool";
const WHY: &str = "reading the login items needs administrator rights";
const LARGEST_LIST: usize = 8 * 1024 * 1024;
const WAIT: u64 = 30;
const SHARED_SECTIONS: [&str; 2] = ["0", "-2"];
const FIELDS: [&str; 7] = [
    "UUID",
    "Name",
    "Developer Name",
    "Type",
    "Disposition",
    "Identifier",
    "Parent Identifier",
];

const ENABLED: u64 = 1;
const ALLOWED: u64 = 2;
const DEVELOPER: u64 = 0x20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    App,
    LoginItem,
    Agent,
    Daemon,
    BackgroundTasks,
}

const KINDS: [(u64, Kind); 5] = [
    (0x2, Kind::App),
    (0x4, Kind::LoginItem),
    (0x8, Kind::Agent),
    (0x10, Kind::Daemon),
    (0x2000, Kind::BackgroundTasks),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Runs {
    AtLogin,
    Background,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub name: String,
    pub developer: Option<String>,
    pub identifier: String,
    pub kind: Kind,
    pub runs: Runs,
    pub enabled: bool,
}

#[derive(Default)]
struct Fields {
    values: HashMap<&'static str, String>,
    next: usize,
}

impl Fields {
    fn take(&mut self, place: usize, value: String) -> bool {
        let in_order = place >= self.next && (place == 0) == (self.next == 0);
        self.values.insert(FIELDS[place], value);
        self.next = place + 1;
        in_order
    }

    fn get(&self, name: &str) -> Option<&String> {
        self.values.get(name)
    }
}

struct Record {
    name: Option<String>,
    developer: Option<String>,
    kind: u64,
    disposition: u64,
    identifier: String,
    parent: Option<String>,
}

fn flags(text: &str) -> Option<u64> {
    let inner = text.trim_end().strip_suffix(')')?.rsplit_once('(')?.1;
    match inner.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => inner.parse().ok(),
    }
}

fn given(text: Option<&String>) -> Option<String> {
    text.map(|t| t.trim())
        .filter(|t| !t.is_empty() && *t != "(null)")
        .map(String::from)
}

impl Record {
    fn of(fields: &Fields) -> Option<Record> {
        Some(Record {
            name: given(Some(fields.get("Name")?)),
            developer: given(fields.get("Developer Name")),
            kind: flags(fields.get("Type")?)?,
            disposition: flags(fields.get("Disposition")?)?,
            identifier: given(fields.get("Identifier"))?,
            parent: given(fields.get("Parent Identifier")),
        })
    }

    fn known_kind(&self) -> Option<Kind> {
        KINDS
            .iter()
            .find(|(bit, _)| self.kind & bit != 0)
            .map(|(_, kind)| *kind)
    }

    fn plain_identifier(&self) -> String {
        match self.identifier.split_once('.') {
            Some((number, rest))
                if !rest.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
            {
                rest.to_string()
            }
            _ => self.identifier.clone(),
        }
    }

    fn maker(&self) -> Option<String> {
        self.developer
            .clone()
            .or_else(|| self.name.clone().filter(|_| self.kind & DEVELOPER != 0))
    }
}

fn section_of(line: &str) -> Option<&str> {
    let uid = line.trim().strip_prefix("Records for UID ")?;
    Some(uid.split_once(" : ").map_or(uid, |(uid, _)| uid).trim())
}

fn item_number(line: &str) -> Option<usize> {
    line.strip_prefix(" #")?.strip_suffix(':')?.parse().ok()
}

fn field(line: &str) -> Option<(usize, String)> {
    let (key, value) = line.trim_start().split_once(':')?;
    let place = FIELDS.iter().position(|f| *f == key)?;
    Some((place, value.trim().to_string()))
}

fn is_rule(line: Option<&&str>) -> bool {
    line.is_some_and(|l| l.len() > 3 && l.bytes().all(|b| b == b'='))
}

fn sections(text: &str) -> Option<HashMap<&str, Vec<Record>>> {
    let mut found: HashMap<&str, Vec<Fields>> = HashMap::new();
    let mut open: Option<&str> = None;
    let lines: Vec<&str> = text.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        if let Some(uid) = section_of(line) {
            let framed = is_rule(lines[..i].last()) && is_rule(lines.get(i + 1));
            if !framed || found.insert(uid, Vec::new()).is_some() {
                return None;
            }
            open = Some(uid);
            continue;
        }
        let Some(items) = open.and_then(|uid| found.get_mut(uid)) else {
            continue;
        };
        if let Some(number) = item_number(line) {
            if number != items.len() + 1 {
                return None;
            }
            items.push(Fields::default());
        } else if let (Some(item), Some((place, value))) = (items.last_mut(), field(line)) {
            if !item.take(place, value) {
                return None;
            }
        }
    }
    found
        .into_iter()
        .map(|(uid, items)| {
            let records: Option<Vec<Record>> = items.iter().map(Record::of).collect();
            Some((uid, records?))
        })
        .collect()
}

pub fn parse(text: &str, uid: &str) -> Option<Vec<Item>> {
    let sections = sections(text)?;
    if !sections.contains_key(uid) {
        return None;
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for section in std::iter::once(uid).chain(SHARED_SECTIONS) {
        let records = sections.get(section).map(Vec::as_slice).unwrap_or_default();
        let makers: HashMap<&str, String> = records
            .iter()
            .filter_map(|r| Some((r.identifier.as_str(), r.maker()?)))
            .collect();
        for r in records {
            if let Some(item) = shown(r, &makers) {
                if seen.insert((item.kind, item.identifier.clone())) {
                    out.push(item);
                }
            }
        }
    }
    out.sort_by_cached_key(|i| (i.runs, i.name.to_lowercase(), i.identifier.clone()));
    Some(out)
}

fn shown(r: &Record, makers: &HashMap<&str, String>) -> Option<Item> {
    let kind = r.known_kind()?;
    let enabled = r.disposition & (ENABLED | ALLOWED) == ENABLED | ALLOWED;
    let known_only = kind == Kind::App && r.disposition & ENABLED == 0;
    if known_only {
        return None;
    }
    let identifier = r.plain_identifier();
    let of_parent = || makers.get(r.parent.as_deref()?).cloned();
    Some(Item {
        name: r.name.clone().unwrap_or_else(|| identifier.clone()),
        developer: r.developer.clone().or_else(of_parent),
        identifier,
        kind,
        runs: if kind == Kind::App {
            Runs::AtLogin
        } else {
            Runs::Background
        },
        enabled,
    })
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub json: bool,
    pub asks: Asks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Asks {
    #[default]
    Never,
    InTerminal,
}

fn unread(why: String) -> ui::Failure {
    ui::Failure {
        what: "The login items could not be read".into(),
        why: vec![format!("{why}; {PLACE} shows them")],
        commands: Vec::new(),
    }
}

fn no_rights(asks: Asks) -> (ui::Failure, i32) {
    match asks {
        Asks::InTerminal => (unread(format!("{WHY}, and none were given")), 1),
        Asks::Never => (
            ui::Failure {
                commands: vec!["heimr login-items".into()],
                ..unread(format!("{WHY}, and {}", ui::no_question()))
            },
            2,
        ),
    }
}

fn has_rights(sys: &dyn System, asks: Asks) -> bool {
    sys.run(SUDO, &["-n", "true"]).is_ok_and(|o| o.ok())
        || asks == Asks::InTerminal && ask_password(sys, WHY)
}

fn dump(sys: &dyn System) -> Result<Vec<u8>, String> {
    let spinner = ui::Spinner::start("reading the login items");
    let out = sys.run_timeout(SUDO, &["-n", SFLTOOL, "dumpbtm"], WAIT);
    spinner.stop();
    let _ = sys.run(SUDO, &["-k"]);
    let out = out.map_err(|e| format!("{e:#}"))?;
    if out.ok() {
        return Ok(out.stdout);
    }
    let said = out.stderr.trim().lines().next().unwrap_or("");
    Err(if said.is_empty() {
        format!("sfltool dumpbtm ended with code {}", out.code)
    } else {
        format!("sfltool dumpbtm failed: {said}")
    })
}

pub fn read(sys: &dyn System) -> Result<Vec<Item>, String> {
    let listed = dump(sys)?;
    if listed.len() > LARGEST_LIST {
        return Err("sfltool dumpbtm printed more than 8 MiB".into());
    }
    let id = sys.run("id", &["-u"]).map_err(|e| format!("{e:#}"))?;
    parse(&String::from_utf8_lossy(&listed), id.stdout_str().trim())
        .ok_or_else(|| "heimr does not support this form of sfltool's output".to_string())
}

fn state(item: &Item) -> &'static str {
    if item.enabled {
        "on"
    } else {
        "off"
    }
}

fn conclusion(items: &[Item]) -> String {
    let on = |runs: Runs| items.iter().filter(|i| i.runs == runs && i.enabled).count();
    let off = items.iter().filter(|i| !i.enabled).count();
    let login = on(Runs::AtLogin);
    let mut text = format!(
        "{} {} at login, {} may run in the background",
        n(login, "app", "apps"),
        if login == 1 { "opens" } else { "open" },
        n(on(Runs::Background), "program", "programs"),
    );
    if off > 0 {
        text.push_str(&format!("; {off} switched off"));
    }
    text + "."
}

fn table(items: &[Item]) -> ui::Table {
    let mut table = ui::Table::new(&["name", "developer", "runs", "state", "identifier"])
        .fit(4)
        .fit(1)
        .fit(0);
    for item in items {
        table.row(vec![
            item.name.clone(),
            item.developer.clone().unwrap_or_default(),
            match item.runs {
                Runs::AtLogin => "at login",
                Runs::Background => "background",
            }
            .into(),
            state(item).into(),
            item.identifier.clone(),
        ]);
    }
    table
}

pub fn show(sys: &dyn System, options: Options) -> Result<i32> {
    if !has_rights(sys, options.asks) {
        let (failure, code) = no_rights(options.asks);
        ui::failure(&failure);
        return Ok(code);
    }
    let items = match read(sys) {
        Ok(items) => items,
        Err(why) => {
            ui::failure(&unread(why));
            return Ok(1);
        }
    };
    if options.json {
        ui::json(&serde_json::to_string_pretty(&items)?);
        return Ok(0);
    }
    if !items.is_empty() {
        ui::table(&table(&items));
        ui::blank();
    }
    ui::note(&format!("heimr only shows this list; change it in {PLACE}"));
    ui::done(Mark::Step, &conclusion(&items));
    Ok(0)
}
