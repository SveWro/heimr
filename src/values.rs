use crate::remote::{base64_decode, base64_plain};
use plist::{Date, Value};
use std::time::{Duration, SystemTime};
use toml_edit::{Datetime, InlineTable, Item, Offset};

pub const LARGEST_DATA: usize = 64 * 1024;
pub const DATA_KEY: &str = "base64";

const FIRST_DATE: &str = "0000-01-01T00:00:00Z";
const LAST_DATE: &str = "9999-12-31T23:59:59Z";
const NO_SUCH_DATE: &str = "a date that does not exist";
const EXAMPLE_DATE: &str = "2026-12-24T08:30:00Z";
const LARGEST_SUGGESTION: usize = 4096;
const JUST_NOW: Duration = Duration::from_secs(3600);
const A_DAY: f64 = 86_400.0;
const FROM_1970_TO_2001: f64 = 978_307_200.0;
const OWN_DATA_KEYS: [&str; 10] = [
    "*ookmark*",
    "*Frame*",
    "*Position*",
    "*WindowPos*",
    "*window.*",
    "*geometry*",
    "*Restoration*",
    "*Cache*",
    "NSTableView*",
    "NSOutlineView*",
];

pub fn encode(bytes: &[u8]) -> String {
    let mut text = base64_plain(bytes);
    while !text.len().is_multiple_of(4) {
        text.push('=');
    }
    text
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = base64_decode(text)?;
    (encode(&bytes) == text).then_some(bytes)
}

fn largest_text() -> usize {
    LARGEST_DATA.div_ceil(3) * 4
}

pub fn data_from_text(text: &str) -> Result<Vec<u8>, String> {
    if text.len() > largest_text() {
        return Err(too_large());
    }
    decode(text).ok_or_else(|| "a text that is not valid Base64".to_string())
}

pub fn too_large() -> String {
    format!("more than {} KiB of binary data", LARGEST_DATA / 1024)
}

pub fn data_size(v: &Value) -> usize {
    match v {
        Value::Data(d) => d.len(),
        Value::Array(a) => a.iter().map(data_size).sum(),
        Value::Dictionary(d) => d.values().map(data_size).sum(),
        _ => 0,
    }
}

pub fn needs_newer_heimr(v: &Value) -> bool {
    match v {
        Value::Data(_) | Value::Date(_) => true,
        Value::Array(a) => a.iter().any(needs_newer_heimr),
        Value::Dictionary(d) => d.values().any(needs_newer_heimr),
        _ => false,
    }
}

pub fn data_text(table: &toml::Table) -> Option<&str> {
    match table.get(DATA_KEY) {
        Some(toml::Value::String(text)) if table.len() == 1 => Some(text),
        _ => None,
    }
}

pub fn data_in_line(line: &str) -> Vec<Vec<u8>> {
    line.split(DATA_KEY)
        .skip(1)
        .filter_map(|rest| {
            let rest = rest.trim_start_matches(['"', '\'']).trim_start();
            let text = rest.strip_prefix('=')?.trim_start();
            let quote = text.chars().next().filter(|c| "\"'".contains(*c))?;
            decode(text[1..].split(quote).next()?)
        })
        .collect()
}

pub fn holds_data(item: &Item) -> bool {
    item.as_table_like()
        .filter(|t| t.len() == 1)
        .and_then(|t| t.get(DATA_KEY))
        .is_some_and(Item::is_str)
}

pub fn data_table(bytes: &[u8]) -> InlineTable {
    let mut table = InlineTable::new();
    table.insert(DATA_KEY, encode(bytes).into());
    table
}

pub fn reads_as_data(d: &plist::Dictionary) -> bool {
    d.len() == 1 && matches!(d.get(DATA_KEY), Some(Value::String(_)))
}

fn instant(text: &str) -> Option<SystemTime> {
    Date::from_xml_format(text).ok().map(SystemTime::from)
}

fn writable(at: SystemTime) -> bool {
    instant(FIRST_DATE).is_some_and(|first| at >= first)
        && instant(LAST_DATE).is_some_and(|last| at < last + Duration::from_secs(1))
}

pub fn dates_can_be_shown(v: &Value) -> bool {
    match v {
        Value::Date(d) => writable(SystemTime::from(*d)),
        Value::Array(a) => a.iter().all(dates_can_be_shown),
        Value::Dictionary(d) => d.values().all(dates_can_be_shown),
        _ => true,
    }
}

pub fn dates_are_utc(xml: &[u8]) -> bool {
    xml.split(|b| *b == b'<').skip(1).all(|part| {
        let end = part
            .iter()
            .position(|b| b.is_ascii_whitespace() || b"/>".contains(b))
            .unwrap_or(part.len());
        let (tag, rest) = part.split_at(end);
        if tag.is_empty() || tag.rsplit(|b| *b == b':').next() != Some(b"date") {
            return true;
        }
        rest.trim_ascii_start()
            .strip_prefix(b">")
            .is_some_and(|text| is_utc(text.trim_ascii()))
    })
}

fn is_utc(text: &[u8]) -> bool {
    let known = |b: &u8| b.is_ascii_digit() || b"-:T.Z".contains(b);
    text.ends_with(b"Z") && text.iter().all(known)
}

pub fn date_from_toml(d: &Datetime) -> Result<Date, String> {
    let (date, time, offset) = match (d.date, d.time, d.offset) {
        (Some(date), Some(time), Some(offset)) => (date, time, offset),
        (Some(_), Some(_), None) => {
            return Err(format!("a date without a time zone; {}", how_to_write()))
        }
        (Some(_), None, _) => return Err(format!("a date without a time; {}", how_to_write())),
        _ => return Err(format!("a time without a date; {}", how_to_write())),
    };
    if time.second > 59 {
        return Err(NO_SUCH_DATE.into());
    }
    if time.nanosecond != 0 {
        return Err(
            "a date with fractions of a second, and a preference keeps whole seconds".into(),
        );
    }
    let east = match offset {
        Offset::Z => 0,
        Offset::Custom { minutes } => i64::from(minutes) * 60,
    };
    let shift = Duration::from_secs(east.unsigned_abs());
    instant(&format!("{date}T{time}Z"))
        .and_then(|at| {
            if east < 0 {
                at.checked_add(shift)
            } else {
                at.checked_sub(shift)
            }
        })
        .filter(|at| writable(*at))
        .map(Date::from)
        .ok_or_else(|| NO_SUCH_DATE.to_string())
}

fn how_to_write() -> String {
    format!("write it in UTC, as in {EXAMPLE_DATE}")
}

pub fn date_to_toml(d: &Date) -> Option<Datetime> {
    if !writable(SystemTime::from(*d)) {
        return None;
    }
    let mut out: Datetime = d.to_xml_format().parse().ok()?;
    if let Some(time) = out.time.as_mut() {
        time.nanosecond = 0;
    }
    Some(out)
}

pub fn date_from_text(text: &str) -> Result<Date, String> {
    text.parse::<Datetime>()
        .map_err(|_| how_to_write())
        .and_then(|d| date_from_toml(&d).map_err(|why| format!("it is {why}")))
}

pub fn changes_on_its_own(key: &str, v: &Value) -> bool {
    changes_at(key, v, SystemTime::now())
}

pub fn changes_at(key: &str, v: &Value, now: SystemTime) -> bool {
    if let Value::Date(d) = v {
        let at = SystemTime::from(*d);
        let apart = at
            .duration_since(now)
            .or_else(|_| now.duration_since(at))
            .unwrap_or_default();
        return apart <= JUST_NOW;
    }
    if key.ends_with("Time") && counts_seconds_to(v, now) {
        return true;
    }
    let size = data_size(v);
    size > LARGEST_SUGGESTION
        || holds_a_bookmark(v)
        || size > 0
            && OWN_DATA_KEYS
                .iter()
                .any(|p| crate::record::glob_match(p, key))
}

fn counts_seconds_to(v: &Value, now: SystemTime) -> bool {
    let seconds = match v {
        Value::Real(r) => *r,
        Value::Integer(i) => i.as_signed().unwrap_or_default() as f64,
        _ => return false,
    };
    let since_1970 = now.duration_since(SystemTime::UNIX_EPOCH);
    let since_1970 = since_1970.unwrap_or_default().as_secs_f64();
    [since_1970, since_1970 - FROM_1970_TO_2001]
        .iter()
        .any(|now| (now - seconds).abs() <= A_DAY)
}

fn is_bookmark(data: &[u8]) -> bool {
    let named_size = data.get(4..8).and_then(|n| n.try_into().ok());
    data.starts_with(b"book")
        && named_size.is_some_and(|n| u32::from_le_bytes(n) as usize == data.len())
}

fn holds_a_bookmark(v: &Value) -> bool {
    match v {
        Value::Data(d) => is_bookmark(d),
        Value::Array(a) => a.iter().any(holds_a_bookmark),
        Value::Dictionary(d) => d.values().any(holds_a_bookmark),
        _ => false,
    }
}
