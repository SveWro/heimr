use crate::plistutil;
use crate::tomlutil::{self, Layer};
use crate::values;
use anyhow::{anyhow, Result};
use plist::{Dictionary, Value};
use serde::de::{Deserialize, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use toml_edit::{Array, ArrayOfTables, DocumentMut, Item, Table, TableLike};

pub const DATE_KEY: &str = "date";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    List,
    Dict,
}

impl Shape {
    pub fn named(ty: &str) -> Option<Shape> {
        match ty {
            "list" | "array" => Some(Shape::List),
            "dict" | "dictionary" => Some(Shape::Dict),
            _ => None,
        }
    }

    pub fn example(self) -> &'static str {
        match self {
            Shape::List => "a list in JSON, as in '[\"a\", \"b\"]'",
            Shape::Dict => "a dictionary in JSON, as in '{\"a\": 1}'",
        }
    }
}

struct Json(Value);

struct AnyValue;

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(AnyValue).map(Json)
    }
}

impl<'de> Visitor<'de> for AnyValue {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a value")
    }

    fn visit_bool<E: Error>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Boolean(v))
    }

    fn visit_i64<E: Error>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Integer(v.into()))
    }

    fn visit_u64<E: Error>(self, v: u64) -> Result<Value, E> {
        i64::try_from(v)
            .map(|v| Value::Integer(v.into()))
            .map_err(|_| too_large(v))
    }

    fn visit_f64<E: Error>(self, v: f64) -> Result<Value, E> {
        if v.fract() == 0.0 && v.abs() >= i64::MAX as f64 {
            return Err(too_large(v));
        }
        Ok(Value::Real(v))
    }

    fn visit_str<E: Error>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_string()))
    }

    fn visit_unit<E: Error>(self) -> Result<Value, E> {
        Err(E::custom("a preference cannot hold null"))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(Json(v)) = seq.next_element()? {
            out.push(v);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let mut out = Dictionary::new();
        while let Some((key, Json(v))) = map.next_entry::<String, Json>()? {
            if out.contains_key(&key) {
                return Err(A::Error::custom(format!("the key {key:?} is there twice")));
            }
            out.insert(key, v);
        }
        special(out).map_err(A::Error::custom)
    }
}

fn too_large<E: Error>(v: impl std::fmt::Display) -> E {
    E::custom(format!("{v} is too large for a number in heimr.toml"))
}

fn special(d: Dictionary) -> Result<Value, String> {
    if values::reads_as_data(&d) {
        let held = d.get(values::DATA_KEY).and_then(Value::as_string);
        let text = held.unwrap_or_default();
        if looks_like_hex(text) {
            return Err(format!(
                "{:?} holds hexadecimal digits, and binary data is written as Base64",
                values::DATA_KEY
            ));
        }
        return values::data_from_text(text)
            .map(Value::Data)
            .map_err(|why| format!("{:?} holds {why}", values::DATA_KEY));
    }
    let date = d
        .get(DATE_KEY)
        .filter(|_| d.len() == 1)
        .and_then(Value::as_string)
        .and_then(|text| values::date_from_text(text).ok());
    Ok(date.map_or(Value::Dictionary(d), Value::Date))
}

pub fn looks_like_hex(text: &str) -> bool {
    text.strip_prefix("0x")
        .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn from_json(text: &str, shape: Shape) -> Result<Value, String> {
    let Json(value) = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match (shape, &value) {
        (Shape::List, Value::Array(_)) | (Shape::Dict, Value::Dictionary(_)) => Ok(value),
        (_, Value::Data(_)) => Err("it is binary data, which --type data takes".into()),
        (_, Value::Date(_)) => Err("it is a date, which --type date takes".into()),
        (_, other) => Err(format!("it is {}", kind(other))),
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Array(_) => "a list",
        Value::Dictionary(_) => "a dictionary",
        Value::String(_) => "a text",
        Value::Boolean(_) => "true or false",
        _ => "a number",
    }
}

pub fn date_kept_as_text(v: &Value) -> Option<&str> {
    match v {
        Value::Array(a) => a.iter().find_map(date_kept_as_text),
        Value::Dictionary(d) => d.values().find_map(date_kept_as_text),
        Value::String(text) => values::date_from_text(text).is_ok().then_some(text),
        _ => None,
    }
}

fn same(a: &toml_edit::Value, b: &toml_edit::Value) -> bool {
    let plain = |v: &toml_edit::Value| {
        let mut bare = v.clone();
        bare.decor_mut().clear();
        let text = format!("v = {bare}");
        let table: toml::Table = text.parse().ok()?;
        plistutil::toml_to_plist(table.get("v")?).map(|v| plistutil::canon(&v))
    };
    plain(a).is_some_and(|a| Some(a) == plain(b))
}

fn vanishes_when_empty(item: &Item) -> bool {
    item.as_table().is_some_and(Table::is_implicit)
        || item.as_inline_table().is_some_and(|t| t.is_dotted())
}

fn gather(table: &mut Table, position: usize) {
    table.set_position(position);
    for (_, item) in table.iter_mut() {
        match item {
            Item::Table(t) => gather(t, position),
            Item::ArrayOfTables(all) => all.iter_mut().for_each(|t| gather(t, position)),
            _ => {}
        }
    }
}

fn settle_tables(old: &mut ArrayOfTables, target: Vec<toml_edit::InlineTable>) {
    let first = old.iter().next().and_then(Table::position);
    let mut pool: Vec<Option<Table>> = old.iter().cloned().map(Some).collect();
    let mut picks: Vec<Option<usize>> = Vec::new();
    old.clear();
    for wanted in target {
        let new = toml_edit::Value::InlineTable(wanted.clone());
        let stays = |t: &Table| same(&t.clone().into_inline_table().into(), &new);
        let pick = pool.iter().position(|t| t.as_ref().is_some_and(stays));
        let kept = pick.and_then(|i| pool[i].take());
        old.push(kept.unwrap_or_else(|| wanted.into_table()));
        picks.push(pick);
    }
    let in_place = picks.iter().all(Option::is_some) && picks.is_sorted();
    if let Some(first) = first.filter(|_| !in_place) {
        old.iter_mut().for_each(|t| gather(t, first));
    }
}

fn only_tables(list: &Array) -> Option<Vec<toml_edit::InlineTable>> {
    let table = |v: &toml_edit::Value| v.as_inline_table().cloned();
    let all: Option<Vec<_>> = list.iter().map(table).collect();
    all.filter(|all| !all.is_empty())
}

pub fn settle(table: &mut dyn TableLike, key: &str, new: toml_edit::Value) {
    let tables = new.as_array().and_then(only_tables);
    let old = table.get_mut(key).and_then(Item::as_array_of_tables_mut);
    if let (Some(old), Some(tables)) = (old, tables) {
        settle_tables(old, tables);
        return;
    }
    let kept = table.get(key).is_some_and(|old| match (old, &new) {
        (old, toml_edit::Value::InlineTable(fields)) => {
            old.is_table_like() && !(fields.is_empty() && vanishes_when_empty(old))
        }
        (old, toml_edit::Value::Array(_)) => old.is_array(),
        (Item::Value(old), new) => same(old, new),
        _ => false,
    });
    let Some(item) = table.get_mut(key).filter(|_| kept) else {
        tomlutil::put(table, key, Item::Value(neat(new)));
        return;
    };
    match new {
        toml_edit::Value::InlineTable(fields) => {
            if let Some(t) = item.as_table_like_mut() {
                settle_fields(t, fields);
            }
            tomlutil::tidy_inline(item);
        }
        toml_edit::Value::Array(target) => {
            let target: Vec<toml_edit::Value> = target.into_iter().map(one_line).collect();
            if let Some(old) = item.as_array_mut() {
                tomlutil::replace_elements(old, &target, &same);
            }
        }
        _ => {}
    }
}

fn settle_fields(t: &mut dyn TableLike, fields: toml_edit::InlineTable) {
    let stale: Vec<String> = t
        .iter()
        .map(|(k, _)| k.to_string())
        .filter(|k| !fields.contains_key(k))
        .collect();
    for k in stale {
        t.remove(&k);
    }
    for (k, v) in fields {
        settle(t, &k, v);
    }
}

fn one_line(mut v: toml_edit::Value) -> toml_edit::Value {
    match &mut v {
        toml_edit::Value::Array(a) => {
            let inner: Vec<_> = std::mem::take(a).into_iter().map(one_line).collect();
            a.extend(inner);
            a.fmt();
        }
        toml_edit::Value::InlineTable(t) => {
            for (_, inner) in t.iter_mut() {
                *inner = one_line(std::mem::replace(inner, false.into()));
            }
            t.fmt();
        }
        _ => {}
    }
    v
}

fn neat(v: toml_edit::Value) -> toml_edit::Value {
    let mut v = one_line(v);
    if let Some(list) = v.as_array_mut() {
        tomlutil::format_array(list);
    }
    v
}

pub fn settle_default(
    doc: &mut DocumentMut,
    layer: &Layer,
    at: tomlutil::DefaultsKey,
    value: toml_edit::Value,
) -> Result<()> {
    let lt = tomlutil::layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let keys = tomlutil::nested_mut(lt, &[at.section, at.domain], true)
        .ok_or_else(|| anyhow!("[{}.\"{}\"] is not a table", at.section, at.domain))?;
    settle(keys, at.key, value);
    Ok(())
}
