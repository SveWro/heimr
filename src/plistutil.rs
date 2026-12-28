use crate::plist_limits::{self, NOT_READABLE};
use crate::values;
use plist::{Dictionary, Value};
use sha2::{Digest, Sha256};

const SHOWN_DATA: usize = 48;

pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.starts_with(b"bplist00")
}

pub fn parse(bytes: &[u8]) -> Option<Value> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return None;
    }
    if !is_binary(bytes) && !values::dates_are_utc(bytes) {
        return None;
    }
    plist_limits::read(bytes)
        .ok()
        .filter(values::dates_can_be_shown)
}

pub fn why_not(bytes: &[u8]) -> &'static str {
    plist_limits::read(bytes).err().unwrap_or(NOT_READABLE)
}

pub fn try_parse_dict(bytes: &[u8]) -> Option<Dictionary> {
    parse(bytes).and_then(|v| v.into_dictionary())
}

pub fn parse_dict(bytes: &[u8]) -> Dictionary {
    try_parse_dict(bytes).unwrap_or_default()
}

fn number(bytes: &[u8]) -> Option<usize> {
    let held = bytes.iter().map(|b| usize::from(*b));
    (bytes.len() <= 8).then(|| held.fold(0, |number, b| number << 8 | b))
}

pub enum Held<'a> {
    Text(&'a [u8]),
    Wide(&'a [u8]),
    Data(&'a [u8]),
}

fn text_or_data<'a>(plist: &'a [u8], at: usize) -> Option<Option<Held<'a>>> {
    let marker = *plist.get(at)?;
    let kind: fn(&'a [u8]) -> Held<'a> = match marker >> 4 {
        4 => Held::Data,
        5 => Held::Text,
        6 => Held::Wide,
        _ => return Some(None),
    };
    let (length, from) = match usize::from(marker & 15) {
        15 => {
            let to = at + 2 + (1usize << (plist.get(at + 1)? & 3));
            (number(plist.get(at + 2..to)?)?, to)
        }
        short => (short, at + 1),
    };
    let width = if marker >> 4 == 6 { 2 } else { 1 };
    let to = length.checked_mul(width)?.checked_add(from)?;
    plist.get(from..to).map(|held| Some(kind(held)))
}

pub fn held_in_binary(plist: &[u8]) -> Option<Vec<Held<'_>>> {
    let end = plist.get(plist.len().checked_sub(32)?..)?;
    let size = usize::from(end[6]);
    let (count, from) = (number(&end[8..16])?, number(&end[24..])?);
    let to = count.checked_mul(size)?.checked_add(from)?;
    let places = plist.get(from..to).filter(|_| (1..=8).contains(&size))?;
    let (mut out, mut unread) = (Vec::new(), plist.len());
    for at in places.chunks_exact(size) {
        let Some(held) = text_or_data(plist, number(at)?)? else {
            continue;
        };
        let (Held::Text(bytes) | Held::Wide(bytes) | Held::Data(bytes)) = &held;
        unread = unread.checked_sub(bytes.len())?;
        out.push(held);
    }
    Some(out)
}

pub fn data_in_xml(xml: &[u8]) -> Vec<Vec<u8>> {
    let text = String::from_utf8_lossy(xml);
    let parts = text.split("<data>").skip(1);
    parts
        .filter_map(|part| {
            let mut held = part.split("</data>").next()?.to_string();
            held.retain(|c| !c.is_whitespace());
            values::decode(&held)
        })
        .collect()
}

pub fn to_xml(v: &Value) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    v.to_writer_xml(&mut out)?;
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    Ok(out)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn int_str(i: &plist::Integer) -> String {
    i.as_signed()
        .map(|x| x.to_string())
        .or_else(|| i.as_unsigned().map(|x| x.to_string()))
        .unwrap_or_default()
}

fn whole_seconds(d: &plist::Date) -> String {
    let text = d.to_xml_format();
    match text.split_once('.') {
        Some((seconds, _)) => format!("{seconds}Z"),
        None => text,
    }
}

pub fn canon(v: &Value) -> String {
    match v {
        Value::Boolean(b) => format!("b:{b}"),
        Value::Integer(i) => format!("i:{}", int_str(i)),
        Value::Real(f) => format!("f:{f}"),
        Value::String(s) => format!("s:{s:?}"),
        Value::Array(a) => format!("[{}]", a.iter().map(canon).collect::<Vec<_>>().join(",")),
        Value::Dictionary(d) => {
            let mut keys: Vec<&String> = d.keys().collect();
            keys.sort();
            let parts: Vec<String> = keys
                .iter()
                .map(|k| format!("{k:?}={}", canon(d.get(k).unwrap())))
                .collect();
            format!("{{{}}}", parts.join(","))
        }
        Value::Data(d) => format!("d:{}", hex(d)),
        Value::Date(d) => format!("t:{}", whole_seconds(d)),
        Value::Uid(u) => format!("u:{}", u.get()),
        _ => "?".into(),
    }
}

pub const NOT_SHOWN: &str = "(holds a secret, not shown)";
pub const MAY_HOLD: &str = "(may hold a secret, not shown)";

pub fn short(v: &Value) -> String {
    match v {
        Value::String(s) if [NOT_SHOWN, MAY_HOLD].contains(&s.as_str()) => s.clone(),
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => int_str(i),
        Value::Real(f) => format!("{f:?}"),
        Value::String(s) => format!("{s:?}"),
        Value::Array(a) => format!("[{} items]", a.len()),
        Value::Dictionary(d) => format!("{{{} keys}}", d.len()),
        Value::Data(d) => short_data(d),
        Value::Date(d) => whole_seconds(d),
        _ => "?".into(),
    }
}

fn short_data(d: &[u8]) -> String {
    let size = crate::output::n(d.len(), "byte", "bytes");
    match d.len() {
        0 => "<0 bytes>".into(),
        1..=8 => format!("<{size} {}>", hex(d)),
        _ => format!("<{size}, sha256 {}>", hex(&Sha256::digest(d)[..4])),
    }
}

pub fn holds_data(v: &toml::Value) -> bool {
    match v {
        toml::Value::Array(a) => a.iter().any(holds_data),
        toml::Value::Table(t) => values::data_text(t).is_some() || t.values().any(holds_data),
        _ => false,
    }
}

pub fn shown_toml(v: &toml::Value) -> String {
    match v {
        toml::Value::Datetime(d) => d.to_string(),
        v if !holds_data(v) => v.to_string(),
        toml::Value::Array(a) => {
            let parts: Vec<String> = a.iter().map(shown_toml).collect();
            format!("[{}]", parts.join(", "))
        }
        toml::Value::Table(t) => match values::data_text(t) {
            Some(text) => values::decode(text).map_or_else(|| v.to_string(), |d| short_data(&d)),
            None => {
                let parts: Vec<String> = t
                    .iter()
                    .map(|(k, x)| format!("{} = {}", toml_edit::Key::new(k), shown_toml(x)))
                    .collect();
                format!("{{ {} }}", parts.join(", "))
            }
        },
        other => other.to_string(),
    }
}

pub fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Boolean(_) => "bool",
        Value::Integer(_) => "int",
        Value::Real(_) => "float",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Dictionary(_) => "dict",
        Value::Data(_) => "data",
        Value::Date(_) => "date",
        _ => "other",
    }
}

pub fn toml_to_plist(v: &toml::Value) -> Option<Value> {
    from_toml(v).ok()
}

pub fn from_toml(v: &toml::Value) -> Result<Value, String> {
    let value = part_from_toml(v)?;
    if values::data_size(&value) > values::LARGEST_DATA {
        return Err(values::too_large());
    }
    Ok(value)
}

fn part_from_toml(v: &toml::Value) -> Result<Value, String> {
    Ok(match v {
        toml::Value::Integer(i) => Value::Integer((*i).into()),
        toml::Value::Float(f) => Value::Real(*f),
        toml::Value::Boolean(b) => Value::Boolean(*b),
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Datetime(d) => Value::Date(values::date_from_toml(d)?),
        toml::Value::Array(a) => {
            Value::Array(a.iter().map(part_from_toml).collect::<Result<_, _>>()?)
        }
        toml::Value::Table(t) => match values::data_text(t) {
            Some(text) => Value::Data(values::data_from_text(text)?),
            None => {
                let mut d = Dictionary::new();
                for (k, x) in t {
                    d.insert(k.clone(), part_from_toml(x)?);
                }
                Value::Dictionary(d)
            }
        },
    })
}

pub fn plist_to_toml_edit(v: &Value) -> Option<toml_edit::Value> {
    (values::data_size(v) <= values::LARGEST_DATA)
        .then(|| part_to_toml_edit(v))
        .flatten()
}

fn part_to_toml_edit(v: &Value) -> Option<toml_edit::Value> {
    match v {
        Value::Boolean(b) => Some(toml_edit::Value::from(*b)),
        Value::Integer(i) => i.as_signed().map(toml_edit::Value::from),
        Value::Real(f) => Some(toml_edit::Value::from(*f)),
        Value::String(s) => Some(toml_edit::Value::from(s.as_str())),
        Value::Array(a) => {
            let mut arr = toml_edit::Array::new();
            for x in a {
                arr.push(part_to_toml_edit(x)?);
            }
            Some(toml_edit::Value::Array(arr))
        }
        Value::Data(d) => Some(toml_edit::Value::InlineTable(values::data_table(d))),
        Value::Date(d) => values::date_to_toml(d).map(toml_edit::Value::from),
        Value::Dictionary(d) if values::reads_as_data(d) => None,
        Value::Dictionary(d) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in d {
                t.insert(k, part_to_toml_edit(x)?);
            }
            Some(toml_edit::Value::InlineTable(t))
        }
        _ => None,
    }
}

fn part_at_fault(v: &Value) -> Option<&Value> {
    match v {
        Value::Array(a) => a.iter().find_map(part_at_fault),
        Value::Dictionary(d) if !values::reads_as_data(d) => d.values().find_map(part_at_fault),
        other => part_to_toml_edit(other).is_none().then_some(other),
    }
}

pub fn unstorable(v: &Value) -> String {
    let what = match part_at_fault(v) {
        Some(Value::Integer(_)) => "an integer above 9223372036854775807".to_string(),
        Some(Value::Dictionary(_)) => {
            format!("a dictionary whose only key is {}", values::DATA_KEY)
        }
        None if values::data_size(v) > values::LARGEST_DATA => values::too_large(),
        _ => "a value".to_string(),
    };
    let verb = match v {
        Value::Dictionary(d) if values::reads_as_data(d) => "is",
        Value::Array(_) | Value::Dictionary(_) => "holds",
        _ => "is",
    };
    format!("{verb} {what}, which heimr.toml cannot store")
}

pub fn xml_fragment(v: &Value) -> anyhow::Result<String> {
    let xml = String::from_utf8(to_xml(v)?)?;
    let open = "<plist version=\"1.0\">";
    let start = xml.find(open).map(|i| i + open.len()).unwrap_or(0);
    let end = xml.rfind("</plist>").unwrap_or(xml.len());
    Ok(xml[start..end].trim().to_string())
}

pub fn write_value_args(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(_)
        | Value::Dictionary(_)
        | Value::Real(_)
        | Value::Data(_)
        | Value::Date(_) => xml_fragment(v).ok().map(|f| vec![f]),
        _ => write_flag(v).map(|(flag, val)| vec![flag.to_string(), val]),
    }
}

pub fn shown_value_args(v: &Value) -> Option<Vec<String>> {
    let args = write_value_args(v)?;
    if values::data_size(v) == 0 {
        return Some(args);
    }
    Some(args.iter().map(|a| with_short_data(a)).collect())
}

fn with_short_data(xml: &str) -> String {
    let (open, close) = ("<data>", "</data>");
    let mut out = String::new();
    let mut rest = xml;
    while let Some((before, (text, after))) = rest
        .split_once(open)
        .and_then(|(before, behind)| Some((before, behind.split_once(close)?)))
    {
        let text: String = text.split_whitespace().collect();
        let shown = match values::decode(&text) {
            Some(data) if data.len() > SHOWN_DATA => format!("{} bytes", data.len()),
            _ => text,
        };
        out.push_str(&format!("{before}{open}{shown}{close}"));
        rest = after;
    }
    out.push_str(rest);
    out
}

pub fn differences(repo: &Value, mac: &Value, limit: usize) -> Vec<String> {
    let containers = |v: &Value| matches!(v, Value::Dictionary(_) | Value::Array(_));
    if !containers(repo) && !containers(mac) {
        return Vec::new();
    }
    let mut out = Vec::new();
    walk_differences("", repo, mac, &mut out, limit);
    if out.len() > limit {
        out.truncate(limit);
        out.push("…".into());
    }
    out
}

fn walk_differences(path: &str, a: &Value, b: &Value, out: &mut Vec<String>, limit: usize) {
    if out.len() > limit {
        return;
    }
    let at = |k: String| {
        if path.is_empty() {
            k
        } else if k.starts_with('[') {
            format!("{path}{k}")
        } else {
            format!("{path}.{k}")
        }
    };
    let pair = |p: String, x: Option<&Value>, y: Option<&Value>, out: &mut Vec<String>| match (x, y)
    {
        (Some(v), Some(w)) => walk_differences(&p, v, w, out, limit),
        (Some(v), None) => out.push(format!("{p}: repo {}, mac absent", short(v))),
        (None, Some(w)) => out.push(format!("{p}: repo absent, mac {}", short(w))),
        (None, None) => {}
    };
    match (a, b) {
        (Value::Dictionary(x), Value::Dictionary(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                pair(at(k.clone()), x.get(k), y.get(k), out);
            }
        }
        (Value::Array(x), Value::Array(y)) => {
            for i in 0..x.len().max(y.len()) {
                pair(at(format!("[{i}]")), x.get(i), y.get(i), out);
            }
        }
        _ => {
            if canon(a) != canon(b) {
                out.push(format!(
                    "{}: repo {}, mac {}",
                    if path.is_empty() { "value" } else { path },
                    short(a),
                    short(b)
                ));
            }
        }
    }
}

pub fn write_flag(v: &Value) -> Option<(&'static str, String)> {
    match v {
        Value::Integer(i) => Some(("-int", int_str(i))),
        Value::Real(f) => Some(("-float", format!("{f}"))),
        Value::Boolean(b) => Some(("-bool", if *b { "true".into() } else { "false".into() })),
        Value::String(s) => Some(("-string", s.clone())),
        _ => None,
    }
}
