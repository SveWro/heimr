use anyhow::{anyhow, bail, Result};
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Layer {
    Shared,
    Profile(String),
    Machine(String),
}

impl Layer {
    pub fn label(&self) -> String {
        match self {
            Layer::Shared => "shared".into(),
            Layer::Profile(p) => format!("profile:{p}"),
            Layer::Machine(m) => format!("machine:{m}"),
        }
    }

    pub fn parse(s: &str) -> Result<Layer> {
        if s == "shared" {
            return Ok(Layer::Shared);
        }
        if let Some(m) = s.strip_prefix("machine:") {
            if m.trim().is_empty() {
                bail!("machine: needs a name, as in machine:Air");
            }
            return Ok(Layer::Machine(m.to_string()));
        }
        if let Some(p) = s.strip_prefix("profile:") {
            if p.trim().is_empty() {
                bail!("profile: needs a name, as in profile:dev");
            }
            return Ok(Layer::Profile(p.to_string()));
        }
        bail!(
            "--to takes here, shared, machine:<name> or profile:<name>, and {s:?} is none of them"
        )
    }

    pub fn file_tag(&self) -> Option<String> {
        let clean = |s: &str| {
            s.chars()
                .map(|c| {
                    if c.is_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect::<String>()
        };
        match self {
            Layer::Shared => None,
            Layer::Profile(p) => Some(clean(p)),
            Layer::Machine(m) => Some(clean(m)),
        }
    }

    fn path(&self) -> Vec<String> {
        match self {
            Layer::Shared => vec![],
            Layer::Profile(p) => vec!["profile".into(), p.clone()],
            Layer::Machine(m) => vec!["machine".into(), m.clone()],
        }
    }
}

pub fn nested_mut<'a>(
    mut t: &'a mut dyn TableLike,
    path: &[&str],
    create: bool,
) -> Option<&'a mut dyn TableLike> {
    for (i, k) in path.iter().enumerate() {
        let last = i + 1 == path.len();
        if create {
            let is_new = !t.contains_key(k);
            if is_new {
                t.insert(k, Item::Table(Table::new()));
            }
            let item = t.get_mut(k)?;
            if is_new && !last {
                if let Some(tbl) = item.as_table_mut() {
                    tbl.set_implicit(true);
                }
            }
            t = item.as_table_like_mut()?;
        } else {
            t = t.get_mut(k)?.as_table_like_mut()?;
        }
    }
    Some(t)
}

pub fn nested_ref<'a>(mut t: &'a dyn TableLike, path: &[&str]) -> Option<&'a dyn TableLike> {
    for k in path {
        t = t.get(k)?.as_table_like()?;
    }
    Some(t)
}

pub fn layer_table_mut<'a>(
    doc: &'a mut DocumentMut,
    layer: &Layer,
    create: bool,
) -> Option<&'a mut dyn TableLike> {
    let path = layer.path();
    let refs: Vec<&str> = path.iter().map(|s| s.as_str()).collect();
    nested_mut(doc.as_table_mut(), &refs, create)
}

pub fn layer_table_ref<'a>(doc: &'a DocumentMut, layer: &Layer) -> Option<&'a dyn TableLike> {
    let path = layer.path();
    let refs: Vec<&str> = path.iter().map(|s| s.as_str()).collect();
    nested_ref(doc.as_table(), &refs)
}

pub fn machine_header(machine: &str) -> String {
    format!("[machine.{}]", toml_edit::Key::new(machine))
}

pub fn sets_default(t: &dyn TableLike, section: &str, domain: &str, key: &str) -> bool {
    let valued = nested_ref(t, &[section, domain])
        .map(|d| d.contains_key(key))
        .unwrap_or(false);
    let unset = format!("-{key}");
    let reset = section == "defaults"
        && nested_ref(t, &["defaults_reset"])
            .and_then(|r| r.get(domain))
            .and_then(Item::as_array)
            .map(|a| {
                a.iter()
                    .any(|v| v.as_str() == Some(key) || v.as_str() == Some(unset.as_str()))
            })
            .unwrap_or(false);
    valued || reset
}

pub fn put(table: &mut dyn TableLike, key: &str, mut item: Item) {
    let reshaped = table
        .get(key)
        .map(|old| old.is_value() != item.is_value())
        .unwrap_or(false);
    if reshaped {
        table.remove(key);
    }
    match table.get_mut(key) {
        Some(slot) => {
            if let (Some(old), Some(new)) = (slot.as_value(), item.as_value_mut()) {
                *new.decor_mut() = old.decor().clone();
            }
            *slot = item;
        }
        None => {
            table.insert(key, item);
        }
    }
}

pub fn put_fields(table: &mut dyn TableLike, key: &str, fields: InlineTable) {
    let Some(item) = table.get_mut(key).filter(|i| i.is_table_like()) else {
        put(table, key, Item::Value(Value::InlineTable(fields)));
        return;
    };
    if let Some(t) = item.as_table_like_mut() {
        let stale: Vec<String> = t
            .iter()
            .map(|(k, _)| k.to_string())
            .filter(|k| !fields.contains_key(k))
            .collect();
        for k in stale {
            t.remove(&k);
        }
        for (k, v) in fields.iter() {
            put(t, k, Item::Value(v.clone()));
        }
    }
    tidy_inline(item);
}

pub fn tidy_inline(item: &mut Item) {
    if let Some(t) = item.as_inline_table_mut() {
        t.fmt();
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DefaultsKey<'a> {
    pub section: &'a str,
    pub domain: &'a str,
    pub key: &'a str,
}

pub fn set_default(
    doc: &mut DocumentMut,
    layer: &Layer,
    at: DefaultsKey,
    value: Value,
) -> Result<()> {
    let DefaultsKey {
        section,
        domain,
        key,
    } = at;
    let lt = layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let dt = nested_mut(lt, &[section, domain], true)
        .ok_or_else(|| anyhow!("[{section}.\"{domain}\"] is not a table"))?;
    put(dt, key, Item::Value(value));
    Ok(())
}

pub fn keep_layer_headers(doc: &mut DocumentMut) {
    for group in ["profile", "machine"] {
        let Some(t) = doc
            .as_table_mut()
            .get_mut(group)
            .and_then(Item::as_table_mut)
        else {
            continue;
        };
        for (_, item) in t.iter_mut() {
            if let Some(layer) = item.as_table_mut() {
                if layer.is_empty() {
                    layer.set_implicit(false);
                }
            }
        }
    }
}

fn decor_commented(decor: &toml_edit::Decor) -> bool {
    decor
        .prefix()
        .and_then(|p| p.as_str())
        .map(|p| p.contains('#'))
        .unwrap_or(false)
}

pub fn key_commented(table: &dyn TableLike, key: &str) -> bool {
    table
        .get_key_value(key)
        .map(|(k, item)| {
            decor_commented(k.leaf_decor())
                || decor_commented(k.dotted_decor())
                || item
                    .as_array()
                    .map(|a| {
                        decor_commented(a.decor())
                            || a.trailing()
                                .as_str()
                                .map(|s| s.contains('#'))
                                .unwrap_or(false)
                    })
                    .unwrap_or(false)
                || item
                    .as_table()
                    .map(|t| decor_commented(t.decor()))
                    .unwrap_or(false)
        })
        .unwrap_or(false)
}

pub fn remove_key(table: &mut dyn TableLike, path: &[&str], key: &str) -> bool {
    let Some((first, rest)) = path.split_first() else {
        return table.remove(key).is_some();
    };
    let Some(child) = table.get_mut(first).and_then(Item::as_table_like_mut) else {
        return false;
    };
    let hit = remove_key(child, rest, key);
    let required = matches!(*first, "terminal" | "wallpaper" | "sudo");
    if hit && child.is_empty() && (required || !key_commented(table, first)) {
        table.remove(first);
    }
    hit
}

pub fn remove_from_array(table: &mut dyn TableLike, path: &[&str], key: &str, name: &str) -> bool {
    let Some(t) = nested_mut(table, path, false) else {
        return false;
    };
    let Some(arr) = t.get_mut(key).and_then(Item::as_array_mut) else {
        return false;
    };
    let hit = remove_where(arr, &|v| value_name(v) == name);
    let bare = arr.is_empty() && !key_commented(t, key);
    if hit && bare {
        remove_key(table, path, key);
    }
    hit
}

pub fn array_has(table: &dyn TableLike, path: &[&str], key: &str, name: &str) -> bool {
    nested_ref(table, path)
        .and_then(|t| t.get(key))
        .and_then(Item::as_array)
        .map(|a| array_contains(a, name))
        .unwrap_or(false)
}

pub fn remove_default(
    doc: &mut DocumentMut,
    layer: &Layer,
    section: &str,
    domain: &str,
    key: &str,
) -> bool {
    layer_table_mut(doc, layer, false)
        .map(|lt| remove_key(lt, &[section, domain], key))
        .unwrap_or(false)
}

pub fn push_reset(doc: &mut DocumentMut, layer: &Layer, domain: &str, key: &str) -> Result<()> {
    let lt = layer_table_mut(doc, layer, true)
        .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
    let rt = nested_mut(lt, &["defaults_reset"], true)
        .ok_or_else(|| anyhow!("[defaults_reset] is not a table"))?;
    let item = rt
        .entry(domain)
        .or_insert(Item::Value(Value::Array(Array::new())));
    let arr = item
        .as_array_mut()
        .ok_or_else(|| anyhow!("defaults_reset.{domain} is not an array"))?;
    let unset = format!("-{key}");
    remove_where(arr, &|v| v.as_str() == Some(unset.as_str()));
    if !arr.iter().any(|v| v.as_str() == Some(key)) {
        let at = arr.len();
        insert_at(arr, at, Value::from(key));
    }
    Ok(())
}

pub fn remove_reset(doc: &mut DocumentMut, layer: &Layer, domain: &str, key: &str) -> bool {
    layer_table_mut(doc, layer, false)
        .map(|lt| remove_from_array(lt, &["defaults_reset"], domain, key))
        .unwrap_or(false)
}

pub fn packages_table_mut<'a>(
    doc: &'a mut DocumentMut,
    layer: &Layer,
    create: bool,
) -> Option<&'a mut dyn TableLike> {
    layer_table_mut(doc, layer, create).and_then(|lt| nested_mut(lt, &["packages"], create))
}

pub fn value_name(v: &Value) -> String {
    match v {
        Value::String(s) => s.value().clone(),
        Value::InlineTable(t) => t
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

pub fn array_contains(arr: &Array, name: &str) -> bool {
    arr.iter().any(|v| value_name(v) == name)
}

fn has_comment(decor: &toml_edit::Decor) -> bool {
    decor_commented(decor)
        || decor
            .suffix()
            .and_then(|s| s.as_str())
            .map(|s| s.contains('#'))
            .unwrap_or(false)
}

fn split_comments(text: Option<&str>) -> (Option<String>, Vec<String>) {
    let text = text.unwrap_or("");
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim();
    let lead = first.starts_with('#').then(|| first.to_string());
    let own = rest
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with('#'))
        .map(String::from)
        .collect();
    (lead, own)
}

fn tail_comment(decor: &toml_edit::Decor) -> Option<String> {
    decor
        .suffix()
        .and_then(|s| s.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with('#'))
        .map(String::from)
}

fn split_suffix(decor: &toml_edit::Decor) -> (Option<String>, Vec<String>) {
    split_comments(decor.suffix().and_then(|s| s.as_str()))
}

fn eol_suffix(tail: &Option<String>) -> String {
    match tail {
        Some(t) => format!(" {t}"),
        None => String::new(),
    }
}

fn join_eol(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, None) => a,
        (None, b) => b,
    }
}

fn prefix_with(eol: Option<&str>, comments: &[String]) -> String {
    let mut out = String::new();
    if let Some(c) = eol {
        out.push(' ');
        out.push_str(c);
    }
    out.push_str("\n  ");
    for c in comments {
        out.push_str(c);
        out.push_str("\n  ");
    }
    out
}

fn own_trailing(eol: Option<&str>, comments: &[String]) -> String {
    let mut out = String::new();
    if let Some(c) = eol {
        out.push(' ');
        out.push_str(c);
        out.push('\n');
    }
    if !comments.is_empty() {
        if out.is_empty() {
            out.push('\n');
        }
        for c in comments {
            out.push_str("  ");
            out.push_str(c);
            out.push('\n');
        }
    }
    out
}

fn rebuild(arr: &mut Array, values: Vec<Value>, trailing: String) {
    let decor = arr.decor().clone();
    let mut out = Array::new();
    for v in values {
        out.push_formatted(v);
    }
    *arr = out;
    *arr.decor_mut() = decor;
    arr.set_trailing(trailing);
}

fn normalize(arr: &mut Array) -> Option<String> {
    let mut values: Vec<Value> = arr.iter().cloned().collect();
    let mut top = None;
    let mut pending: Vec<String> = Vec::new();
    for i in 0..values.len() {
        let (lead, own) = split_comments(values[i].decor().prefix().and_then(|p| p.as_str()));
        let (tail, after) = split_suffix(values[i].decor());
        let mut lines = std::mem::take(&mut pending);
        lines.extend(own);
        values[i].decor_mut().set_prefix(prefix_with(None, &lines));
        values[i].decor_mut().set_suffix(eol_suffix(&tail));
        if let Some(l) = lead {
            if i == 0 {
                top = Some(l);
            } else {
                let joined = join_eol(tail_comment(values[i - 1].decor()), Some(l));
                values[i - 1].decor_mut().set_suffix(eol_suffix(&joined));
            }
        }
        pending = after;
    }
    let trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let (trail_lead, trail_own) = split_comments(Some(&trailing));
    let mut lines = pending;
    lines.extend(trail_own);
    let trailing = match (trail_lead, values.last_mut()) {
        (Some(l), Some(last)) => {
            let joined = join_eol(tail_comment(last.decor()), Some(l));
            last.decor_mut().set_suffix(eol_suffix(&joined));
            own_trailing(None, &lines)
        }
        (Some(l), None) => {
            top = join_eol(top, Some(l));
            own_trailing(None, &lines)
        }
        (None, _) => own_trailing(None, &lines),
    };
    rebuild(arr, values, trailing);
    top
}

fn with_top(values: &mut [Value], top: Option<String>) {
    if let (Some(t), Some(first)) = (top, values.first_mut()) {
        let (_, own) = split_comments(first.decor().prefix().and_then(|p| p.as_str()));
        first.decor_mut().set_prefix(prefix_with(Some(&t), &own));
    }
}

pub fn remove_where(arr: &mut Array, gone: &dyn Fn(&Value) -> bool) -> bool {
    let values: Vec<Value> = arr.iter().cloned().collect();
    if !values.iter().any(gone) {
        return false;
    }
    let indent = indent_of(arr);
    let tall = multiline(arr);
    let trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let (trail_lead, trail_own) = split_comments(Some(&trailing));
    let mut kept: Vec<Value> = Vec::new();
    let mut own_carry: Vec<String> = Vec::new();
    let mut eol_carry: Option<String> = None;
    let mut prev_kept = true;
    for (i, mut v) in values.into_iter().enumerate() {
        let (lead, own) = split_comments(v.decor().prefix().and_then(|p| p.as_str()));
        let (tail, after) = split_suffix(v.decor());
        let lead = if i == 0 || prev_kept { lead } else { None };
        if gone(&v) {
            eol_carry = join_eol(eol_carry.take(), lead);
            own_carry.extend(own);
            own_carry.extend(after);
            prev_kept = false;
            continue;
        }
        let eol = join_eol(eol_carry.take(), lead);
        let mut all = std::mem::take(&mut own_carry);
        all.extend(own);
        v.decor_mut().set_prefix(prefix_with(eol.as_deref(), &all));
        v.decor_mut().set_suffix(eol_suffix(&tail));
        own_carry = after;
        kept.push(v);
        prev_kept = true;
    }
    let trail_lead = if prev_kept { trail_lead } else { None };
    let eol = join_eol(eol_carry.take(), trail_lead);
    let mut lines = std::mem::take(&mut own_carry);
    lines.extend(trail_own);
    rebuild(arr, kept, own_trailing(eol.as_deref(), &lines));
    finish(arr, &indent, tall);
    true
}

fn indent_of(arr: &Array) -> String {
    arr.iter()
        .filter_map(|v| v.decor().prefix().and_then(|p| p.as_str()))
        .find_map(|p| {
            let (_, last) = p.rsplit_once('\n')?;
            (!last.is_empty() && last.chars().all(|c| c == ' ' || c == '\t'))
                .then(|| last.to_string())
        })
        .unwrap_or_else(|| "  ".into())
}

fn multiline(arr: &Array) -> bool {
    arr.iter().any(|v| {
        v.decor()
            .prefix()
            .and_then(|p| p.as_str())
            .map(|p| p.contains('\n'))
            .unwrap_or(false)
    }) || arr
        .trailing()
        .as_str()
        .map(|t| t.contains('\n'))
        .unwrap_or(false)
}

fn reindent(arr: &mut Array, indent: &str) {
    if indent == "  " {
        return;
    }
    let fix = |t: &str| t.replace("\n  ", &format!("\n{indent}"));
    for v in arr.iter_mut() {
        let d = v.decor_mut();
        if let Some(p) = d.prefix().and_then(|p| p.as_str()).map(fix) {
            d.set_prefix(p);
        }
    }
    let t = fix(arr.trailing().as_str().unwrap_or(""));
    arr.set_trailing(t);
}

pub fn format_array(arr: &mut Array) {
    let indent = indent_of(arr);
    let tall = multiline(arr);
    layout(arr, tall);
    reindent(arr, &indent);
}

fn finish(arr: &mut Array, indent: &str, tall: bool) {
    layout(arr, tall);
    reindent(arr, indent);
}

fn layout(arr: &mut Array, tall: bool) {
    let n = arr.len();
    let trailing_text = arr.trailing().as_str().unwrap_or("").to_string();
    let trailing_comment = trailing_text.contains('#');
    let commented = trailing_comment || arr.iter().any(|v| has_comment(v.decor()));
    if n > 3 || commented || (tall && n > 0) {
        let mut carry: Option<String> = None;
        let mut carry_own: Vec<String> = Vec::new();
        let mut last_tail: Option<String> = None;
        let mut last_after: Vec<String> = Vec::new();
        for (i, v) in arr.iter_mut().enumerate() {
            let decor = v.decor_mut();
            let (lead, own) = split_comments(decor.prefix().and_then(|p| p.as_str()));
            let (tail, after) = split_suffix(decor);
            let eol = join_eol(carry.take(), lead);
            let mut lines = std::mem::take(&mut carry_own);
            lines.extend(own);
            decor.set_prefix(prefix_with(eol.as_deref(), &lines));
            decor.set_suffix("");
            if i + 1 == n {
                last_tail = tail;
                last_after = after;
            } else {
                carry = tail;
                carry_own = after;
            }
        }
        let (trail_lead, trail_own) = split_comments(Some(&trailing_text));
        let eol = join_eol(last_tail, trail_lead);
        last_after.extend(trail_own);
        let mut trailing = own_trailing(eol.as_deref(), &last_after);
        if trailing.is_empty() {
            trailing.push('\n');
        }
        arr.set_trailing(trailing);
        arr.set_trailing_comma(true);
    } else {
        for (i, v) in arr.iter_mut().enumerate() {
            v.decor_mut().set_prefix(if i == 0 { "" } else { " " });
            v.decor_mut().set_suffix("");
        }
        arr.set_trailing("");
        arr.set_trailing_comma(false);
    }
}

pub fn sort_key(v: &Value) -> String {
    let name = value_name(v);
    name.rsplit('/').next().unwrap_or(&name).to_lowercase()
}

fn prepared(mut value: Value) -> Value {
    let (_, own) = split_comments(value.decor().prefix().and_then(|p| p.as_str()));
    let (tail, _) = split_suffix(value.decor());
    value.decor_mut().set_prefix(prefix_with(None, &own));
    value.decor_mut().set_suffix(eol_suffix(&tail));
    value
}

pub fn element_with_comments(arr: &Array, i: usize) -> Option<Value> {
    let mut v = arr.get(i)?.clone();
    let (_, own) = split_comments(v.decor().prefix().and_then(|p| p.as_str()));
    let (tail, _) = split_suffix(v.decor());
    let next_lead = match arr.get(i + 1) {
        Some(n) => split_comments(n.decor().prefix().and_then(|p| p.as_str())).0,
        None => split_comments(arr.trailing().as_str()).0,
    };
    let eol = join_eol(tail, next_lead);
    v.decor_mut().set_prefix(prefix_with(None, &own));
    v.decor_mut().set_suffix(eol_suffix(&eol));
    Some(v)
}

pub fn insert_at(arr: &mut Array, pos: usize, value: Value) {
    let indent = indent_of(arr);
    let tall = multiline(arr);
    let top = normalize(arr);
    let trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let mut values: Vec<Value> = arr.iter().cloned().collect();
    let pos = pos.min(values.len());
    values.insert(pos, prepared(value));
    with_top(&mut values, top);
    rebuild(arr, values, trailing);
    finish(arr, &indent, tall);
}

pub fn replace_elements(arr: &mut Array, target: &[Value], same: &dyn Fn(&Value, &Value) -> bool) {
    let indent = indent_of(arr);
    let tall = multiline(arr);
    let top = normalize(arr);
    let mut trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let mut pool: Vec<Option<Value>> = arr.iter().cloned().map(Some).collect();
    let mut claimed = vec![false; pool.len()];
    let mut picks: Vec<Option<usize>> = Vec::new();
    for t in target {
        let hit = (0..pool.len())
            .find(|&i| !claimed[i] && pool[i].as_ref().map(|v| same(v, t)).unwrap_or(false));
        if let Some(i) = hit {
            claimed[i] = true;
        }
        picks.push(hit);
    }
    let mut carry: Vec<Vec<String>> = vec![Vec::new(); pool.len()];
    let mut pending: Vec<String> = Vec::new();
    for i in 0..pool.len() {
        if claimed[i] {
            carry[i] = std::mem::take(&mut pending);
        } else if let Some(v) = &pool[i] {
            pending.extend(split_comments(v.decor().prefix().and_then(|p| p.as_str())).1);
        }
    }
    let mut values: Vec<Value> = Vec::new();
    for (t, pick) in target.iter().zip(&picks) {
        let v = match pick {
            Some(i) => {
                let mut v = pool[*i].take().unwrap_or_else(|| t.clone());
                if !carry[*i].is_empty() {
                    let (_, own) = split_comments(v.decor().prefix().and_then(|p| p.as_str()));
                    let mut lines = std::mem::take(&mut carry[*i]);
                    lines.extend(own);
                    v.decor_mut().set_prefix(prefix_with(None, &lines));
                }
                v
            }
            None => prepared(t.clone()),
        };
        values.push(v);
    }
    if !pending.is_empty() {
        let (lead, own) = split_comments(Some(&trailing));
        pending.extend(own);
        trailing = own_trailing(lead.as_deref(), &pending);
    }
    if values.is_empty() {
        let (_, own) = split_comments(Some(&trailing));
        trailing = own_trailing(top.as_deref(), &own);
    } else {
        with_top(&mut values, top);
    }
    rebuild(arr, values, trailing);
    finish(arr, &indent, tall);
}

pub fn array_frame(arr: &Array) -> (Option<String>, Vec<String>) {
    let top = match arr.get(0) {
        Some(first) => split_comments(first.decor().prefix().and_then(|p| p.as_str())).0,
        None => split_comments(arr.trailing().as_str()).0,
    };
    let mut tail = match arr.get(arr.len().wrapping_sub(1)) {
        Some(last) => split_suffix(last.decor()).1,
        None => Vec::new(),
    };
    tail.extend(split_comments(arr.trailing().as_str()).1);
    (top, tail)
}

pub fn element_comments(v: &Value) -> (Vec<String>, Option<String>) {
    let (_, own) = split_comments(v.decor().prefix().and_then(|p| p.as_str()));
    let (eol, _) = split_suffix(v.decor());
    (own, eol)
}

pub fn set_comments(v: &mut Value, own: &[String], eol: Option<String>) {
    v.decor_mut().set_prefix(prefix_with(None, own));
    v.decor_mut().set_suffix(eol_suffix(&eol));
}

pub fn set_elements(arr: &mut Array, values: Vec<Value>, top: Option<String>, tail: Vec<String>) {
    let indent = indent_of(arr);
    let tall = multiline(arr);
    let mut values: Vec<Value> = values.into_iter().map(prepared).collect();
    let trailing = if values.is_empty() {
        own_trailing(top.as_deref(), &tail)
    } else {
        with_top(&mut values, top);
        own_trailing(None, &tail)
    };
    rebuild(arr, values, trailing);
    finish(arr, &indent, tall);
}

pub fn insert_sorted(arr: &mut Array, value: Value) {
    let indent = indent_of(arr);
    let tall = multiline(arr);
    let top = normalize(arr);
    let trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let value = prepared(value);
    let mut values: Vec<Value> = arr.iter().cloned().collect();
    let sorted = values
        .windows(2)
        .all(|w| sort_key(&w[0]) <= sort_key(&w[1]));
    if sorted {
        let key = sort_key(&value);
        let pos = values
            .iter()
            .position(|v| sort_key(v) > key)
            .unwrap_or(values.len());
        values.insert(pos, value);
    } else {
        values.push(value);
    }
    with_top(&mut values, top);
    rebuild(arr, values, trailing);
    finish(arr, &indent, tall);
}

pub fn set_string_array(table: &mut dyn TableLike, key: &str, items: &[String]) {
    let mut arr = table
        .get(key)
        .and_then(Item::as_array)
        .cloned()
        .unwrap_or_default();
    let indent = indent_of(&arr);
    let tall = multiline(&arr);
    let top = normalize(&mut arr);
    let mut trailing = arr.trailing().as_str().unwrap_or("").to_string();
    let mut spare: Vec<Value> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut left: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for i in items {
        *left.entry(i.as_str()).or_default() += 1;
    }
    for mut v in arr.iter().cloned() {
        let (_, own) = split_comments(v.decor().prefix().and_then(|p| p.as_str()));
        let kept = match v.as_str().and_then(|s| left.get_mut(s)) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        };
        if kept {
            if !pending.is_empty() {
                let mut lines = std::mem::take(&mut pending);
                lines.extend(own);
                v.decor_mut().set_prefix(prefix_with(None, &lines));
            }
            spare.push(v);
        } else {
            pending.extend(own);
        }
    }
    if !pending.is_empty() {
        let (lead, own) = split_comments(Some(&trailing));
        pending.extend(own);
        trailing = own_trailing(lead.as_deref(), &pending);
    }
    let mut values = Vec::new();
    for s in items {
        values.push(
            match spare.iter().position(|v| v.as_str() == Some(s.as_str())) {
                Some(i) => spare.remove(i),
                None => Value::from(s.as_str()),
            },
        );
    }
    if values.is_empty() {
        let (_, own) = split_comments(Some(&trailing));
        trailing = own_trailing(top.as_deref(), &own);
    } else {
        with_top(&mut values, top);
    }
    rebuild(&mut arr, values, trailing);
    finish(&mut arr, &indent, tall);
    put(table, key, Item::Value(Value::Array(arr)));
}
