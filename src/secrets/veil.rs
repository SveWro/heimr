use super::seen::Seen;
use crate::base::Shared;
use crate::commands::Row;
use crate::ctx::Ctx;
use crate::merge::{merge3_beside, Merged, Prefer};
use crate::model::Val;
use crate::plistutil::{self, MAY_HOLD, NOT_SHOWN};
use crate::secrets::template::SHORTEST_VALUE;
use plist::Value;
use toml_edit::visit_mut::{visit_value_mut, VisitMut};
use toml_edit::{DocumentMut, Value as Written};

const FIRST_MARK: u32 = 0xF8000;
const LAST_MARK: u32 = 0xFFFFD;

pub struct Veil<'a> {
    seen: Option<Seen<'a>>,
    unsure: bool,
}

impl<'a> Veil<'a> {
    pub fn over(ctx: &'a Ctx<'a>) -> Veil<'a> {
        let seen = Seen::open(ctx);
        Veil {
            unsure: seen.trouble().is_some(),
            seen: Some(seen).filter(|seen| !seen.is_empty()),
        }
    }

    fn known(&self, text: &str) -> bool {
        let seen = self.seen.as_ref();
        seen.is_some_and(|seen| !seen.found(None, &[text], &[]).is_empty())
    }

    pub fn instead_of(&self, text: &str) -> Option<&'static str> {
        match self.known(text) {
            true => Some(NOT_SHOWN),
            false => (self.unsure && text.len() >= SHORTEST_VALUE).then_some(MAY_HOLD),
        }
    }

    pub fn line(&self, line: &str) -> String {
        match self.instead_of(line) {
            Some(hidden) => format!("{}{hidden}", line.get(..1).unwrap_or_default()),
            None => line.into(),
        }
    }

    pub fn text(&self, text: &str) -> String {
        self.instead_of(text).unwrap_or(text).into()
    }

    pub fn key(&self, key: &str) -> String {
        match self.known(key) {
            true => NOT_SHOWN.into(),
            false => key.into(),
        }
    }

    pub fn value(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => Value::String(self.text(text)),
            Value::Data(data) => match self.instead_of(&String::from_utf8_lossy(data)) {
                Some(hidden) => Value::String(hidden.into()),
                None => value.clone(),
            },
            Value::Integer(number) => match self.instead_of(&number.to_string()) {
                Some(hidden) => Value::String(hidden.into()),
                None => value.clone(),
            },
            Value::Array(list) => Value::Array(list.iter().map(|v| self.value(v)).collect()),
            Value::Dictionary(dict) => {
                let shown = dict.iter().map(|(k, v)| (self.key(k), self.value(v)));
                Value::Dictionary(shown.collect())
            }
            other => other.clone(),
        }
    }

    fn side(&self, side: &Option<Val>) -> Option<Val> {
        match side {
            Some(Val::Plist(value)) => Some(Val::Plist(self.value(value))),
            Some(Val::List(list)) => {
                Some(Val::List(list.iter().map(|text| self.text(text)).collect()))
            }
            other => other.clone(),
        }
    }

    pub fn row(&self, row: &Row) -> Row {
        let mut entry = row.entry.clone();
        if self.seen.is_some() || self.unsure {
            entry.repo = self.side(&entry.repo);
            entry.mac = self.side(&entry.mac);
        }
        Row {
            entry,
            status: row.status,
        }
    }
}

struct Covering<'v> {
    veil: &'v Veil<'v>,
    covered: Vec<String>,
}

impl VisitMut for Covering<'_> {
    fn visit_value_mut(&mut self, value: &mut Written) {
        let text = match value {
            Written::String(text) => text.value().clone(),
            Written::Integer(number) => number.value().to_string(),
            _ => return visit_value_mut(self, value),
        };
        let Some(hidden) = self.veil.instead_of(&text) else {
            return;
        };
        let known = self.covered.iter().position(|t| *t == text);
        let at = known.unwrap_or_else(|| {
            self.covered.push(text);
            self.covered.len() - 1
        });
        let mark = char::from_u32(FIRST_MARK + at as u32).unwrap_or(' ');
        let decor = value.decor().clone();
        *value = Written::from(format!("{hidden}{mark}"));
        *value.decor_mut() = decor;
    }
}

fn unmarked(text: &str) -> String {
    let mark = |c: char| (FIRST_MARK..=LAST_MARK).contains(&u32::from(c));
    text.chars().filter(|c| !mark(*c)).collect()
}

fn over_the_sides(veil: &Veil, texts: [&str; 3], shared: &Shared) -> Option<Merged> {
    let mut covering = Covering {
        veil,
        covered: Vec::new(),
    };
    let mut sides = Vec::new();
    for text in texts {
        let mut side: DocumentMut = text.parse().ok()?;
        covering.visit_document_mut(&mut side);
        sides.push(side.to_string());
    }
    merge3_beside([&sides[0], &sides[1], &sides[2]], Prefer::Neither, shared).ok()
}

pub fn conflicts(ctx: &Ctx, texts: [&str; 3], shared: &Shared, merged: Merged) -> Merged {
    let veil = Veil::over(ctx);
    if veil.seen.is_none() && !veil.unsure {
        return merged;
    }
    let told = over_the_sides(&veil, texts, shared);
    let told = told.filter(|told| told.conflicts.len() == merged.conflicts.len());
    let mut told = told.unwrap_or_else(|| {
        let mut merged = merged;
        for conflict in &mut merged.conflicts {
            conflict.ours = NOT_SHOWN.into();
            conflict.theirs = NOT_SHOWN.into();
        }
        merged
    });
    for conflict in &mut told.conflicts {
        conflict.path = veil.key(&unmarked(&conflict.path));
        conflict.ours = unmarked(&conflict.ours);
        conflict.theirs = unmarked(&conflict.theirs);
    }
    for reason in &mut told.reasons {
        *reason = veil.key(&unmarked(reason));
    }
    told
}

pub fn hide_in_commands(ctx: &Ctx, value: &Value, args: &[String]) {
    if let Some(last) = args.last() {
        if Veil::over(ctx).value(value) != *value {
            crate::ui::never_show(last);
        }
    }
}

pub fn short(ctx: &Ctx, value: &Value) -> String {
    plistutil::short(&Veil::over(ctx).value(value))
}
