use serde_json::Value;

pub fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

fn add(out: &mut Vec<String>, name: String) {
    let bundle = name.len() > ".app".len() && name.ends_with(".app") && !name.contains('/');
    if bundle && !out.contains(&name) {
        out.push(name);
    }
}

pub fn from_raw_artifacts(raw: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for x in raw
        .iter()
        .filter(|x| x.get(0).and_then(Value::as_str) == Some(":app"))
    {
        let mut apps: Vec<String> = x
            .get(1)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(file_name)
            .collect();
        if let (Some(target), Some(last)) = (
            x.get(2).and_then(|o| o[":target"].as_str()),
            apps.last_mut(),
        ) {
            *last = file_name(target);
        }
        for a in apps {
            add(&mut out, a);
        }
    }
    out
}

pub fn from_artifacts(artifacts: &[Value]) -> Vec<String> {
    let mut out = Vec::new();
    for list in artifacts.iter().filter_map(|a| a["app"].as_array()) {
        let mut last: Option<String> = None;
        for app in list {
            if let Some(name) = app.as_str() {
                if let Some(done) = last.replace(file_name(name)) {
                    add(&mut out, done);
                }
            } else if let Some(target) = app["target"].as_str() {
                last = Some(file_name(target));
            }
        }
        if let Some(done) = last {
            add(&mut out, done);
        }
    }
    out
}

fn zap_paths<'v>(stanzas: impl Iterator<Item = &'v Value>, keys: [&str; 2]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for stanza in stanzas {
        for key in keys {
            match &stanza[key] {
                Value::String(s) => out.push(s.clone()),
                Value::Array(list) => {
                    out.extend(list.iter().filter_map(Value::as_str).map(String::from))
                }
                _ => {}
            }
        }
    }
    out
}

pub fn zap_from_artifacts(artifacts: &[Value]) -> Vec<String> {
    zap_paths(
        artifacts
            .iter()
            .flat_map(|a| a["zap"].as_array().into_iter().flatten()),
        ["trash", "delete"],
    )
}

pub fn zap_from_raw_artifacts(raw: &[Value]) -> Vec<String> {
    zap_paths(
        raw.iter()
            .filter(|x| x.get(0).and_then(Value::as_str) == Some(":zap"))
            .filter_map(|x| x.get(1)),
        [":trash", ":delete"],
    )
}

fn quoted(text: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix('"')?;
    Some(rest.split('"').next().unwrap_or("").to_string())
}

pub fn from_cask_file(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let l = line.trim_start();
        let Some(rest) = l.strip_prefix("app ").filter(|r| r.starts_with('"')) else {
            continue;
        };
        let next = lines
            .peek()
            .filter(|_| l.split(" #").next().unwrap_or(l).trim_end().ends_with(','))
            .map(|n| n.trim_start())
            .filter(|n| n.starts_with("target:"));
        let target = l
            .split_once("target:")
            .or_else(|| next.and_then(|n| n.split_once("target:")))
            .and_then(|(_, rest)| quoted(rest));
        if let Some(a) = target.or_else(|| quoted(rest)) {
            add(&mut out, file_name(&a));
        }
    }
    out
}
