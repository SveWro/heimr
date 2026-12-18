use plist::{Dictionary, Value};
use std::io::Cursor;

pub fn parse(bytes: &[u8]) -> Option<Value> {
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return None;
    }
    Value::from_reader(Cursor::new(bytes)).ok()
}

pub fn try_parse_dict(bytes: &[u8]) -> Option<Dictionary> {
    parse(bytes).and_then(|v| v.into_dictionary())
}

pub fn parse_dict(bytes: &[u8]) -> Dictionary {
    try_parse_dict(bytes).unwrap_or_default()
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
        Value::Date(d) => format!("t:{}", d.to_xml_format()),
        Value::Uid(u) => format!("u:{}", u.get()),
        _ => "?".into(),
    }
}

pub fn short(v: &Value) -> String {
    match v {
        Value::Boolean(b) => b.to_string(),
        Value::Integer(i) => int_str(i),
        Value::Real(f) => format!("{f:?}"),
        Value::String(s) => format!("{s:?}"),
        Value::Array(a) => format!("[{} items]", a.len()),
        Value::Dictionary(d) => format!("{{{} keys}}", d.len()),
        Value::Data(d) => format!("<{} bytes>", d.len()),
        Value::Date(d) => d.to_xml_format(),
        _ => "?".into(),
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
    match v {
        toml::Value::Integer(i) => Some(Value::Integer((*i).into())),
        toml::Value::Float(f) => Some(Value::Real(*f)),
        toml::Value::Boolean(b) => Some(Value::Boolean(*b)),
        toml::Value::String(s) => Some(Value::String(s.clone())),
        toml::Value::Array(a) => a
            .iter()
            .map(toml_to_plist)
            .collect::<Option<Vec<_>>>()
            .map(Value::Array),
        toml::Value::Table(t) => {
            let mut d = Dictionary::new();
            for (k, x) in t {
                d.insert(k.clone(), toml_to_plist(x)?);
            }
            Some(Value::Dictionary(d))
        }
        _ => None,
    }
}

pub fn plist_to_toml_edit(v: &Value) -> Option<toml_edit::Value> {
    match v {
        Value::Boolean(b) => Some(toml_edit::Value::from(*b)),
        Value::Integer(i) => i.as_signed().map(toml_edit::Value::from),
        Value::Real(f) => Some(toml_edit::Value::from(*f)),
        Value::String(s) => Some(toml_edit::Value::from(s.as_str())),
        Value::Array(a) => {
            let mut arr = toml_edit::Array::new();
            for x in a {
                arr.push(plist_to_toml_edit(x)?);
            }
            Some(toml_edit::Value::Array(arr))
        }
        Value::Dictionary(d) => {
            let mut t = toml_edit::InlineTable::new();
            for (k, x) in d {
                t.insert(k, plist_to_toml_edit(x)?);
            }
            Some(toml_edit::Value::InlineTable(t))
        }
        _ => None,
    }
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
        Value::Array(_) | Value::Dictionary(_) | Value::Real(_) => {
            xml_fragment(v).ok().map(|f| vec![f])
        }
        _ => write_flag(v).map(|(flag, val)| vec![flag.to_string(), val]),
    }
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
