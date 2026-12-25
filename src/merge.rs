use crate::tomlutil;
use anyhow::{Context, Result};
use std::collections::{HashMap, HashSet};
use toml_edit::{Array, DocumentMut, Item, Key, Table, TableLike, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Prefer {
    Neither,
    Ours,
    Theirs,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub path: String,
    pub ours: String,
    pub theirs: String,
}

#[derive(Debug)]
pub struct Merged {
    pub text: String,
    pub conflicts: Vec<Conflict>,
}

pub fn canon_value(v: &Value) -> String {
    match v {
        Value::String(s) => format!("s{:?}", s.value()),
        Value::Integer(i) => format!("i{}", i.value()),
        Value::Float(f) => format!("f{:?}", f.value()),
        Value::Boolean(b) => format!("b{}", b.value()),
        Value::Datetime(d) => format!("d{}", d.value()),
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(canon_value).collect::<Vec<_>>().join(",")
        ),
        Value::InlineTable(t) => canon_table(t),
    }
}

fn canon_table(t: &dyn TableLike) -> String {
    let mut parts: Vec<String> = t
        .iter()
        .map(|(k, item)| format!("{k:?}={}", canon_item(item)))
        .collect();
    parts.sort();
    format!("{{{}}}", parts.join(","))
}

fn canon_item(item: &Item) -> String {
    match item {
        Item::None => String::new(),
        Item::Value(v) => canon_value(v),
        Item::Table(t) => canon_table(t),
        Item::ArrayOfTables(a) => format!(
            "[[{}]]",
            a.iter()
                .map(|t| canon_table(t))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn empty_list(item: Option<&Item>) -> bool {
    matches!(item, Some(Item::Value(Value::Array(a))) if a.is_empty())
}

fn show_value(v: &Value) -> String {
    let mut v = v.clone();
    v.decor_mut().clear();
    let text = v.to_string().trim().to_string();
    if text.chars().count() > 60 {
        format!("{}…", text.chars().take(59).collect::<String>())
    } else {
        text
    }
}

fn show(item: Option<&Item>) -> String {
    match item {
        None | Some(Item::None) => "nothing".into(),
        Some(Item::Value(v)) => show_value(v),
        Some(Item::Table(_)) | Some(Item::ArrayOfTables(_)) => "a table".into(),
    }
}

fn identity(v: &Value) -> String {
    match v {
        Value::String(s) => s.value().to_string(),
        Value::InlineTable(t) => match (t.get("name").and_then(Value::as_str), t.get("id")) {
            (Some(n), _) => n.to_string(),
            (None, Some(id)) => format!("#{}", canon_value(id)),
            (None, None) => canon_value(v),
        },
        other => canon_value(other),
    }
}

fn repeatable(id: &str) -> bool {
    id == "spacer" || id.starts_with("spacer:") || id.starts_with("other:")
}

fn trimmed(v: &[String]) -> Vec<String> {
    v.iter().map(|l| l.trim().to_string()).collect()
}

fn union(o: &[String], t: &[String]) -> Vec<String> {
    let (ko, kt) = (trimmed(o), trimmed(t));
    let pairs = lcs(&ko, &kt);
    let matched: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let mut spare: HashMap<&str, usize> = HashMap::new();
    for (i, k) in ko.iter().enumerate() {
        if !matched.contains(&i) {
            *spare.entry(k.as_str()).or_default() += 1;
        }
    }
    let mut take = |k: &str| -> bool {
        match spare.get_mut(k) {
            Some(n) if *n > 0 => {
                *n -= 1;
                true
            }
            _ => false,
        }
    };
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (pi, pj) in pairs {
        out.extend_from_slice(&o[i..pi]);
        for x in j..pj {
            if !take(&kt[x]) {
                out.push(t[x].clone());
            }
        }
        out.push(o[pi].clone());
        i = pi + 1;
        j = pj + 1;
    }
    out.extend_from_slice(&o[i..]);
    for x in j..t.len() {
        if !take(&kt[x]) {
            out.push(t[x].clone());
        }
    }
    out
}

fn gaps(base_len: usize, side_len: usize, pairs: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let to_base: HashMap<usize, usize> = pairs.iter().map(|&(i, j)| (j, i)).collect();
    let mut out = vec![Vec::new(); base_len + 1];
    let mut gap = 0;
    for j in 0..side_len {
        match to_base.get(&j) {
            Some(&i) => gap = i + 1,
            None => out[gap].push(j),
        }
    }
    out
}

fn merge_lines(b: &[String], o: &[String], t: &[String]) -> Vec<String> {
    if o == b || o == t {
        return t.to_vec();
    }
    if t == b {
        return o.to_vec();
    }
    let (kb, ko, kt) = (trimmed(b), trimmed(o), trimmed(t));
    if ko == kt || kt == kb {
        return o.to_vec();
    }
    if ko == kb {
        return t.to_vec();
    }
    LineMerge::new([b, o, t], [kb, ko, kt]).merge()
}

struct LineMerge<'a> {
    b: &'a [String],
    o: &'a [String],
    t: &'a [String],
    kb: Vec<String>,
    ko: Vec<String>,
    kt: Vec<String>,
    b_o: HashMap<usize, usize>,
    b_t: HashMap<usize, usize>,
    o_at: HashSet<usize>,
    t_at: HashSet<usize>,
    go: Vec<Vec<usize>>,
    gt: Vec<Vec<usize>>,
    skip_o: HashSet<usize>,
    skip_t: HashSet<usize>,
}

impl<'a> LineMerge<'a> {
    fn new([b, o, t]: [&'a [String]; 3], [kb, ko, kt]: [Vec<String>; 3]) -> Self {
        let bo = lcs(&kb, &ko);
        let bt = lcs(&kb, &kt);
        LineMerge {
            b_o: bo.iter().copied().collect(),
            b_t: bt.iter().copied().collect(),
            o_at: bo.iter().map(|p| p.1).collect(),
            t_at: bt.iter().map(|p| p.1).collect(),
            go: gaps(b.len(), o.len(), &bo),
            gt: gaps(b.len(), t.len(), &bt),
            b,
            o,
            t,
            kb,
            ko,
            kt,
            skip_o: HashSet::new(),
            skip_t: HashSet::new(),
        }
    }

    fn merge(mut self) -> Vec<String> {
        self.skip_moved();
        let mut start = 0;
        for g in 0..=self.b.len() {
            if g == self.b.len() || (self.b_o.contains_key(&g) && self.b_t.contains_key(&g)) {
                self.skip_inserted_twice(start, g);
                start = g + 1;
            }
        }
        self.assemble()
    }

    fn single(&self, x: &str) -> bool {
        let n = |k: &[String]| k.iter().filter(|y| y.as_str() == x).count();
        n(&self.kb) <= 1 && n(&self.ko) <= 1 && n(&self.kt) <= 1
    }

    fn skip_moved(&mut self) {
        for (i, k) in self.kb.iter().enumerate() {
            if self.b_o.contains_key(&i) || self.b_t.contains_key(&i) || !self.single(k) {
                continue;
            }
            let ho = (0..self.ko.len()).find(|j| !self.o_at.contains(j) && self.ko[*j] == *k);
            let ht = (0..self.kt.len()).find(|j| !self.t_at.contains(j) && self.kt[*j] == *k);
            match (ho, ht) {
                (Some(_), Some(j)) | (None, Some(j)) => {
                    self.skip_t.insert(j);
                }
                (Some(j), None) => {
                    self.skip_o.insert(j);
                }
                (None, None) => {}
            }
        }
    }

    fn skip_inserted_twice(&mut self, start: usize, end: usize) {
        let mut ours: HashMap<&str, usize> = HashMap::new();
        for gap in &self.go[start..=end] {
            for &j in gap {
                if !self.skip_o.contains(&j) && self.single(&self.ko[j]) {
                    *ours.entry(self.ko[j].as_str()).or_default() += 1;
                }
            }
        }
        for gg in start..=end {
            let same_gap: HashSet<&str> =
                self.go[gg].iter().map(|&j| self.ko[j].as_str()).collect();
            for &k in &self.gt[gg] {
                if self.skip_t.contains(&k)
                    || !self.single(&self.kt[k])
                    || same_gap.contains(self.kt[k].as_str())
                {
                    continue;
                }
                if let Some(c) = ours.get_mut(self.kt[k].as_str()) {
                    if *c > 0 {
                        *c -= 1;
                        self.skip_t.insert(k);
                    }
                }
            }
        }
    }

    fn assemble(&self) -> Vec<String> {
        let (b, o, t) = (self.b, self.o, self.t);
        let pick = |side: &[String], at: &[usize], skip: &HashSet<usize>| -> Vec<String> {
            at.iter()
                .filter(|j| !skip.contains(j))
                .map(|&j| side[j].clone())
                .collect()
        };
        let mut out = Vec::new();
        for g in 0..=b.len() {
            out.extend(union(
                &pick(o, &self.go[g], &self.skip_o),
                &pick(t, &self.gt[g], &self.skip_t),
            ));
            if g == b.len() {
                break;
            }
            if let (Some(&j), Some(&k)) = (self.b_o.get(&g), self.b_t.get(&g)) {
                out.push(if o[j] == b[g] && t[k] != b[g] {
                    t[k].clone()
                } else {
                    o[j].clone()
                });
            }
        }
        out
    }
}

fn prefix_lines(s: &str) -> (Vec<String>, String) {
    let mut lines: Vec<String> = s.split_inclusive('\n').map(String::from).collect();
    let indent = match lines.last() {
        Some(l) if !l.ends_with('\n') && l.trim().is_empty() => lines.pop().unwrap_or_default(),
        _ => String::new(),
    };
    (lines, indent)
}

fn merge_prefix(b: &str, o: &str, t: &str) -> String {
    if o == b || o == t {
        return t.to_string();
    }
    if t == b {
        return o.to_string();
    }
    let (bl, bi) = prefix_lines(b);
    let (ol, oi) = prefix_lines(o);
    let (tl, ti) = prefix_lines(t);
    let lines = merge_lines(&bl, &ol, &tl);
    let indent = if oi != bi { oi } else { ti };
    let mut out = String::new();
    for (n, l) in lines.iter().enumerate() {
        out.push_str(l);
        let more = n + 1 < lines.len() || !indent.is_empty();
        if more && !l.ends_with('\n') {
            out.push('\n');
        }
    }
    out.push_str(&indent);
    out
}

fn layer_relative(path: &[String], k: &str) -> Vec<String> {
    let skip = match path.first().map(String::as_str) {
        Some("machine") | Some("profile") if path.len() >= 2 => 2,
        _ => 0,
    };
    let mut rel: Vec<String> = path.iter().skip(skip).cloned().collect();
    rel.push(k.to_string());
    rel
}

fn preference(rel: &[String]) -> bool {
    match rel.first().map(String::as_str) {
        Some("defaults") | Some("defaults_host") => rel.len() >= 3,
        Some("apps") => rel.len() >= 4 && rel[2] == "values",
        _ => false,
    }
}

fn unit(rel: &[String]) -> bool {
    match rel.first().map(String::as_str) {
        Some("apps") => rel.len() == 2,
        Some("tap") => rel.len() == 1,
        _ => false,
    }
}

fn dock_list(rel: &[String]) -> bool {
    rel.len() == 2 && rel[0] == "dock" && (rel[1] == "left" || rel[1] == "right")
}

fn anchor(at: usize, matched: &HashMap<usize, usize>) -> Option<usize> {
    (0..at).rev().find_map(|j| matched.get(&j).copied())
}

fn lcs(a: &[String], b: &[String]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len(), b.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n && j < m {
        if a[i] == b[j] {
            out.push((i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

struct Side {
    ids: Vec<String>,
    vals: Vec<String>,
    looks: Vec<String>,
    elems: Vec<Value>,
    top: Option<String>,
    tail: Vec<String>,
    sorted: bool,
}

fn side(arr: &Array) -> Side {
    let elems: Vec<Value> = (0..arr.len())
        .filter_map(|i| tomlutil::element_with_comments(arr, i))
        .collect();
    let keys: Vec<String> = arr.iter().map(tomlutil::sort_key).collect();
    let (top, tail) = tomlutil::array_frame(arr);
    Side {
        ids: arr.iter().map(identity).collect(),
        vals: arr.iter().map(canon_value).collect(),
        looks: elems.iter().map(|v| v.to_string()).collect(),
        elems,
        top,
        tail,
        sorted: keys.windows(2).all(|w| w[0] <= w[1]),
    }
}

fn ordered_like(base: &Side, keep: &Side, other: &Side, repeats: bool) -> Vec<Value> {
    let mut ids: Vec<String> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    for (k, (id, elem)) in keep.ids.iter().zip(&keep.elems).enumerate() {
        let untouched = base
            .ids
            .iter()
            .position(|b| b == id)
            .is_some_and(|i| base.vals.get(i) == keep.vals.get(k));
        let gone_there = untouched && !other.ids.contains(id);
        if !gone_there {
            ids.push(id.clone());
            values.push(elem.clone());
        }
    }
    let count = |list: &[String], id: &String| list.iter().filter(|x| *x == id).count();
    for (k, id) in other.ids.iter().enumerate() {
        let known = if repeats && repeatable(id) {
            count(&other.ids[..k], id) < count(&base.ids, id)
        } else {
            base.ids.contains(id) || ids.contains(id)
        };
        if known {
            continue;
        }
        let at = other.ids[..k]
            .iter()
            .rev()
            .find_map(|before| ids.iter().position(|x| x == before))
            .map(|p| p + 1)
            .unwrap_or(0);
        ids.insert(at, id.clone());
        if let Some(elem) = other.elems.get(k) {
            values.insert(at.min(values.len()), elem.clone());
        }
    }
    if repeats {
        trim_repeats((base, keep, other), &mut ids, &mut values);
    }
    values
}

fn shared_names(sides: &[&Side]) -> bool {
    sides.iter().any(|s| {
        let mut seen: HashSet<&String> = HashSet::new();
        s.ids.iter().any(|id| !repeatable(id) && !seen.insert(id))
    })
}

fn trim_repeats(counts: (&Side, &Side, &Side), ids: &mut Vec<String>, values: &mut Vec<Value>) {
    let (base, keep, other) = counts;
    let count = |list: &[String], id: &str| list.iter().filter(|x| *x == id).count();
    let repeated: HashSet<String> = ids.iter().filter(|id| repeatable(id)).cloned().collect();
    for id in repeated {
        let target =
            (count(&keep.ids, &id) + count(&other.ids, &id)).saturating_sub(count(&base.ids, &id));
        while count(ids, &id) > target {
            let Some(at) = ids.iter().rposition(|x| *x == id) else {
                break;
            };
            ids.remove(at);
            if at < values.len() {
                values.remove(at);
            }
        }
    }
}

fn only_removed(kept: Option<&Item>, base: Option<&Item>) -> bool {
    let (Some(kept), Some(base)) = (kept.and_then(Item::as_array), base.and_then(Item::as_array))
    else {
        return false;
    };
    if kept.is_empty() || kept.len() >= base.len() {
        return false;
    }
    let mut rest = base.iter().map(canon_value);
    kept.iter()
        .map(canon_value)
        .all(|c| rest.by_ref().any(|b| b == c))
}

fn rekey(sides: &mut [&mut Side]) {
    let mut twice: HashSet<String> = HashSet::new();
    for s in sides.iter() {
        let mut seen: HashSet<&String> = HashSet::new();
        for id in &s.ids {
            if !seen.insert(id) {
                twice.insert(id.clone());
            }
        }
    }
    for s in sides.iter_mut() {
        for i in 0..s.ids.len() {
            if !twice.contains(&s.ids[i]) {
                continue;
            }
            if let Some(id) = s
                .elems
                .get(i)
                .and_then(Value::as_inline_table)
                .and_then(|t| t.get("id"))
            {
                s.ids[i] = format!("#{}", canon_value(id));
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Pick {
    Ours(usize),
    Theirs(usize),
}

struct Slot {
    pick: Pick,
    base: Option<usize>,
    added: bool,
}

fn only_index(s: &Side, id: &str) -> Option<usize> {
    let mut hits = (0..s.ids.len()).filter(|&i| s.ids[i] == id);
    match (hits.next(), hits.next()) {
        (Some(i), None) => Some(i),
        _ => None,
    }
}

fn merge_element_comments(b: Option<&Value>, o: &Value, t: &Value, v: &mut Value) {
    let (b_own, b_eol) = b.map(tomlutil::element_comments).unwrap_or_default();
    let (o_own, o_eol) = tomlutil::element_comments(o);
    let (t_own, t_eol) = tomlutil::element_comments(t);
    let own = merge_lines(&b_own, &o_own, &t_own);
    let eol = if o_eol != b_eol { o_eol } else { t_eol };
    let (now_own, now_eol) = tomlutil::element_comments(v);
    if now_own != own || now_eol != eol {
        tomlutil::set_comments(v, &own, eol);
    }
}

fn merge_comments(b: &Side, o: &Side, t: &Side, values: &mut [Value], repeats: bool) {
    for v in values.iter_mut() {
        let id = identity(v);
        if repeats && repeatable(&id) {
            continue;
        }
        let (Some(oi), Some(ti)) = (only_index(o, &id), only_index(t, &id)) else {
            continue;
        };
        let base = only_index(b, &id).map(|bi| &b.elems[bi]);
        merge_element_comments(base, &o.elems[oi], &t.elems[ti], v);
    }
}

fn merge_comments_in_place(b: &Side, o: &Side, t: &Side, values: &mut [Value]) {
    let o_b: HashMap<usize, usize> = lcs(&b.ids, &o.ids)
        .into_iter()
        .map(|(i, j)| (j, i))
        .collect();
    for (j, v) in values.iter_mut().enumerate() {
        let base = o_b
            .get(&j)
            .copied()
            .or_else(|| only_index(o, &o.ids[j]).and_then(|_| only_index(b, &o.ids[j])))
            .map(|i| &b.elems[i]);
        merge_element_comments(base, &o.elems[j], &t.elems[j], v);
    }
}

fn moved_ids(b: &Side, s: &Side, pairs: &[(usize, usize)]) -> Vec<String> {
    let kept_base: HashSet<usize> = pairs.iter().map(|p| p.0).collect();
    let kept_side: HashSet<usize> = pairs.iter().map(|p| p.1).collect();
    let removed: HashSet<&str> = (0..b.ids.len())
        .filter(|i| !kept_base.contains(i))
        .map(|i| b.ids[i].as_str())
        .collect();
    (0..s.ids.len())
        .filter(|j| !kept_side.contains(j) && removed.contains(s.ids[*j].as_str()))
        .map(|j| s.ids[j].clone())
        .collect()
}

fn keeps_unchanged(b: &Side, other: &Side, ids: &[String]) -> bool {
    ids.iter().all(|id| {
        let n = |s: &Side| s.ids.iter().filter(|x| *x == id).count();
        let bv: Vec<&String> = (0..b.ids.len())
            .filter(|&i| b.ids[i] == *id)
            .map(|i| &b.vals[i])
            .collect();
        let ov: Vec<&String> = (0..other.ids.len())
            .filter(|&i| other.ids[i] == *id)
            .map(|i| &other.vals[i])
            .collect();
        n(b) == n(other) && bv == ov
    })
}

fn same_order(o: &Side, t: &Side) -> bool {
    let in_o: HashSet<&str> = o.ids.iter().map(String::as_str).collect();
    let in_t: HashSet<&str> = t.ids.iter().map(String::as_str).collect();
    let shared = |s: &Side, other: &HashSet<&str>| -> Vec<String> {
        s.ids
            .iter()
            .filter(|i| other.contains(i.as_str()))
            .cloned()
            .collect()
    };
    shared(o, &in_t) == shared(t, &in_o)
}

fn frame(b: &Side, o: &Side, t: &Side) -> (Option<String>, Vec<String>) {
    let top = if o.top == b.top && t.top != b.top {
        t.top.clone()
    } else {
        o.top.clone()
    };
    (top, merge_lines(&b.tail, &o.tail, &t.tail))
}

struct ListMerge<'a> {
    b: Side,
    o: Side,
    t: Side,
    bo: Vec<(usize, usize)>,
    bt: Vec<(usize, usize)>,
    b_o: HashMap<usize, usize>,
    b_t: HashMap<usize, usize>,
    o_b: HashMap<usize, usize>,
    t_b: HashMap<usize, usize>,
    prefer: Prefer,
    list: ListAt<'a>,
    slots: Vec<Slot>,
    used: HashSet<usize>,
    again: Vec<usize>,
    local: Vec<Conflict>,
}

impl<'a> ListMerge<'a> {
    fn new(b: Side, o: Side, t: Side, prefer: Prefer, list: ListAt<'a>) -> Self {
        let bo = lcs(&b.ids, &o.ids);
        let bt = lcs(&b.ids, &t.ids);
        ListMerge {
            b_o: bo.iter().copied().collect(),
            b_t: bt.iter().copied().collect(),
            o_b: bo.iter().map(|&(i, j)| (j, i)).collect(),
            t_b: bt.iter().map(|&(i, k)| (k, i)).collect(),
            bo,
            bt,
            b,
            o,
            t,
            prefer,
            list,
            slots: Vec::new(),
            used: HashSet::new(),
            again: Vec::new(),
            local: Vec::new(),
        }
    }

    fn reordered_against_changes(&self) -> bool {
        let (b, o, t) = (&self.b, &self.o, &self.t);
        let o_changed = o.vals != b.vals;
        let t_changed = t.vals != b.vals;
        let o_moved = moved_ids(b, o, &self.bo);
        let t_moved = moved_ids(b, t, &self.bt);
        ((!o_moved.is_empty() && t_changed) || (!t_moved.is_empty() && o_changed))
            && !(same_order(o, t)
                && keeps_unchanged(b, t, &o_moved)
                && keeps_unchanged(b, o, &t_moved))
    }

    fn clash(&mut self, what: &str, ours: String, theirs: String) {
        self.local.push(Conflict {
            path: format!("{}[{what}]", self.list.path),
            ours,
            theirs,
        });
    }

    fn by_look(&self, i: usize, j: usize, k: usize) -> Pick {
        let (b, o, t) = (&self.b, &self.o, &self.t);
        if o.looks[j] == b.looks[i] && t.looks[k] != b.looks[i] {
            Pick::Theirs(k)
        } else {
            Pick::Ours(j)
        }
    }

    fn place_ours(&mut self) {
        for j in 0..self.o.ids.len() {
            match self.o_b.get(&j).copied() {
                Some(i) => self.place_kept(i, j),
                None => self.place_added(j),
            }
        }
    }

    fn place_kept(&mut self, i: usize, j: usize) {
        match self.b_t.get(&i).copied() {
            None => self.removed_there(i, j),
            Some(k) => {
                self.used.insert(k);
                let pick = self.pick_both(i, j, k);
                self.slots.push(Slot {
                    pick,
                    base: Some(i),
                    added: false,
                });
            }
        }
    }

    fn removed_there(&mut self, i: usize, j: usize) {
        if self.o.vals[j] == self.b.vals[i] {
            return;
        }
        match self.prefer {
            Prefer::Ours => self.slots.push(Slot {
                pick: Pick::Ours(j),
                base: Some(i),
                added: false,
            }),
            Prefer::Theirs => {}
            Prefer::Neither => {
                let (id, ours) = (self.o.ids[j].clone(), show_value(&self.o.elems[j]));
                self.clash(&id, ours, "removed".into());
            }
        }
    }

    fn pick_both(&mut self, i: usize, j: usize, k: usize) -> Pick {
        if self.t.vals[k] == self.b.vals[i] {
            self.by_look(i, j, k)
        } else if self.o.vals[j] == self.b.vals[i] {
            Pick::Theirs(k)
        } else if self.o.vals[j] == self.t.vals[k] {
            self.by_look(i, j, k)
        } else {
            match self.prefer {
                Prefer::Ours => Pick::Ours(j),
                Prefer::Theirs => Pick::Theirs(k),
                Prefer::Neither => {
                    let id = self.o.ids[j].clone();
                    let (ours, theirs) =
                        (show_value(&self.o.elems[j]), show_value(&self.t.elems[k]));
                    self.clash(&id, ours, theirs);
                    Pick::Ours(j)
                }
            }
        }
    }

    fn place_added(&mut self, j: usize) {
        let here = anchor(j, &self.o_b);
        let repeats = self.list.repeats;
        let twin = (0..self.t.ids.len()).find(|k| {
            !self.t_b.contains_key(k)
                && !self.used.contains(k)
                && self.t.ids[*k] == self.o.ids[j]
                && (!repeats || !repeatable(&self.o.ids[j]) || anchor(*k, &self.t_b) == here)
        });
        let mut pick = Pick::Ours(j);
        if let Some(k) = twin {
            self.used.insert(k);
            if self.t.vals[k] != self.o.vals[j] {
                match self.prefer {
                    Prefer::Ours => {}
                    Prefer::Theirs => pick = Pick::Theirs(k),
                    Prefer::Neither => {
                        let id = self.o.ids[j].clone();
                        let (ours, theirs) =
                            (show_value(&self.o.elems[j]), show_value(&self.t.elems[k]));
                        self.clash(&id, ours, theirs);
                    }
                }
            }
        }
        self.slots.push(Slot {
            pick,
            base: None,
            added: true,
        });
    }

    fn removed_here(&mut self) {
        for i in 0..self.b.ids.len() {
            if self.b_o.contains_key(&i) {
                continue;
            }
            let Some(k) = self.b_t.get(&i).copied() else {
                continue;
            };
            self.used.insert(k);
            if self.t.vals[k] == self.b.vals[i] {
                continue;
            }
            match self.prefer {
                Prefer::Ours => {}
                Prefer::Theirs => self.again.push(k),
                Prefer::Neither => {
                    let (id, theirs) = (self.t.ids[k].clone(), show_value(&self.t.elems[k]));
                    self.clash(&id, "removed".into(), theirs);
                }
            }
        }
    }

    fn place_theirs(&mut self) {
        for k in 0..self.t.ids.len() {
            let fresh = !self.t_b.contains_key(&k) && !self.used.contains(&k);
            if !fresh && !self.again.contains(&k) {
                continue;
            }
            let pos = self.slot_after_theirs(k);
            self.slots.insert(
                pos,
                Slot {
                    pick: Pick::Theirs(k),
                    base: self.t_b.get(&k).copied(),
                    added: true,
                },
            );
        }
    }

    fn slot_after_theirs(&self, k: usize) -> usize {
        let mut pos = 0;
        for kk in (0..k).rev() {
            let at = match self.t_b.get(&kk) {
                Some(&ii) => self.slots.iter().position(|s| s.base == Some(ii)),
                None => self.slots.iter().position(|s| s.pick == Pick::Theirs(kk)),
            };
            if let Some(p) = at {
                pos = p + 1;
                break;
            }
        }
        while pos < self.slots.len()
            && self.slots[pos].added
            && matches!(self.slots[pos].pick, Pick::Ours(_))
        {
            pos += 1;
        }
        pos
    }

    fn values(&self) -> Vec<Value> {
        let mut values: Vec<Value> = self
            .slots
            .iter()
            .map(|s| match s.pick {
                Pick::Ours(j) => self.o.elems[j].clone(),
                Pick::Theirs(k) => self.t.elems[k].clone(),
            })
            .collect();
        merge_comments(&self.b, &self.o, &self.t, &mut values, self.list.repeats);
        if self.o.sorted && self.t.sorted && (self.b.sorted || self.b.ids.is_empty()) {
            values.sort_by_key(tomlutil::sort_key);
        }
        values
    }
}

fn is_table(item: Option<&Item>) -> bool {
    item.map(Item::is_table_like).unwrap_or(false)
}

fn fresh(item: &Item) -> Item {
    match item {
        Item::Table(t) => {
            let mut out = Table::new();
            out.set_implicit(t.is_implicit());
            out.set_dotted(t.is_dotted());
            *out.decor_mut() = t.decor().clone();
            for (k, v) in t.iter() {
                if let Some((key, _)) = t.get_key_value(k) {
                    out.insert_formatted(key, fresh(v));
                }
            }
            Item::Table(out)
        }
        other => other.clone(),
    }
}

fn insert_new(ours: &mut dyn TableLike, key: &Key, item: Item) {
    let name = key.get().to_string();
    let as_value = match &item {
        Item::Table(t) => Some(Item::Value(Value::InlineTable(
            t.clone().into_inline_table(),
        ))),
        _ => None,
    };
    ours.entry_format(key).or_insert(item);
    if !ours.contains_key(&name) {
        if let Some(v) = as_value {
            ours.insert(&name, v);
        }
    }
}

fn key_prefix(t: Option<&dyn TableLike>, k: &str) -> Option<String> {
    t.and_then(|t| t.get_key_value(k)).map(|(key, _)| {
        key.leaf_decor()
            .prefix()
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string()
    })
}

fn value_decor(t: Option<&dyn TableLike>, k: &str) -> Option<String> {
    t.and_then(|t| t.get(k)).and_then(Item::as_value).map(|v| {
        format!(
            "{}\u{1}{}",
            v.decor().prefix().and_then(|p| p.as_str()).unwrap_or(""),
            v.decor().suffix().and_then(|p| p.as_str()).unwrap_or("")
        )
    })
}

fn table_decor(t: Option<&dyn TableLike>, k: &str) -> Option<String> {
    t.and_then(|t| t.get(k)).and_then(Item::as_table).map(|t| {
        t.decor()
            .prefix()
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string()
    })
}

fn take_key_prefix(ours: &mut dyn TableLike, theirs: &dyn TableLike, k: &str) {
    let wanted = theirs
        .get_key_value(k)
        .map(|(key, _)| key.leaf_decor().clone());
    if let (Some(d), Some(mut key)) = (wanted, ours.key_mut(k)) {
        *key.leaf_decor_mut() = d;
    }
}

fn merge_key_prefix(
    base: Option<&dyn TableLike>,
    ours: &mut dyn TableLike,
    theirs: &dyn TableLike,
    k: &str,
    before: Option<String>,
) {
    let fresh_key = base.map(|b| !b.contains_key(k)).unwrap_or(true);
    let bp = key_prefix(base, k).or_else(|| fresh_key.then(String::new));
    let op = before.or_else(|| key_prefix(Some(&*ours), k));
    let tp = key_prefix(Some(theirs), k);
    if let (Some(b), Some(o), Some(t)) = (&bp, &op, &tp) {
        let want = merge_prefix(b, o, t);
        if key_prefix(Some(&*ours), k).as_ref() != Some(&want) {
            if let Some(mut key) = ours.key_mut(k) {
                key.leaf_decor_mut().set_prefix(want);
            }
        }
    } else if op == bp && tp != bp {
        take_key_prefix(ours, theirs, k);
    }
}

fn table_suffix(t: Option<&dyn TableLike>, k: &str) -> Option<String> {
    t.and_then(|t| t.get(k)).and_then(Item::as_table).map(|t| {
        t.decor()
            .suffix()
            .and_then(|p| p.as_str())
            .unwrap_or("")
            .to_string()
    })
}

fn follow_format(
    base: Option<&dyn TableLike>,
    ours: &mut dyn TableLike,
    theirs: &dyn TableLike,
    k: &str,
) {
    let fresh_key = base.map(|b| !b.contains_key(k)).unwrap_or(true);
    merge_key_prefix(base, ours, theirs, k, None);
    let bv = value_decor(base, k);
    let ov = value_decor(Some(&*ours), k);
    let tv = value_decor(Some(theirs), k);
    let commented = |d: &Option<String>| d.as_deref().map(|s| s.contains('#')).unwrap_or(false);
    let take = if fresh_key {
        !commented(&ov) && commented(&tv)
    } else {
        ov == bv && tv != bv
    };
    if take {
        if let (Some(src), Some(dst)) = (
            theirs
                .get(k)
                .and_then(Item::as_value)
                .map(|v| v.decor().clone()),
            ours.get_mut(k).and_then(Item::as_value_mut),
        ) {
            *dst.decor_mut() = src;
        }
    }
    let bt = table_decor(base, k).or_else(|| fresh_key.then(String::new));
    let ot = table_decor(Some(&*ours), k);
    let tt = table_decor(Some(theirs), k);
    if let (Some(b), Some(o), Some(t)) = (&bt, &ot, &tt) {
        let want = merge_prefix(b, o, t);
        if want != *o {
            if let Some(dst) = ours.get_mut(k).and_then(Item::as_table_mut) {
                dst.decor_mut().set_prefix(want);
            }
        }
    } else if ot == bt && tt != bt {
        if let (Some(src), Some(dst)) = (
            theirs
                .get(k)
                .and_then(Item::as_table)
                .map(|t| t.decor().clone()),
            ours.get_mut(k).and_then(Item::as_table_mut),
        ) {
            *dst.decor_mut() = src;
        }
    }
    let bs = table_suffix(base, k).or_else(|| fresh_key.then(String::new));
    let os = table_suffix(Some(&*ours), k);
    let ts = table_suffix(Some(theirs), k);
    if let (Some(o), Some(t)) = (&os, &ts) {
        let ours_plain = o != t && os != bs && ts != bs && o.trim().is_empty();
        if (os == bs && ts != bs) || ours_plain {
            if let Some(dst) = ours.get_mut(k).and_then(Item::as_table_mut) {
                dst.decor_mut().set_suffix(t.clone());
            }
        }
    }
}

fn replace_with(ours: &mut dyn TableLike, theirs: &dyn TableLike, k: &str, keep_decor: bool) {
    let Some((key, item)) = theirs.get_key_value(k) else {
        ours.remove(k);
        return;
    };
    if !ours.contains_key(k) {
        insert_new(ours, key, fresh(item));
        return;
    }
    let old = ours
        .get(k)
        .and_then(Item::as_value)
        .map(|v| v.decor().clone());
    let mut item = fresh(item);
    if let (true, Some(d), Some(v)) = (keep_decor, old, item.as_value_mut()) {
        *v.decor_mut() = d;
    }
    if let Some(slot) = ours.get_mut(k) {
        *slot = item;
    }
}

fn order(t: &dyn TableLike) -> Vec<String> {
    t.iter().map(|(k, _)| k.to_string()).collect()
}

fn follow_order(base: Option<&dyn TableLike>, ours: &mut Table, theirs: &dyn TableLike) {
    let Some(base) = base else { return };
    let (b, o, t) = (order(base), order(ours), order(theirs));
    let common = |v: &[String], a: &[String], c: &[String]| -> Vec<String> {
        v.iter()
            .filter(|k| a.contains(k) && c.contains(k))
            .cloned()
            .collect()
    };
    let (ob, bo, tb) = (common(&o, &b, &t), common(&b, &o, &t), common(&t, &b, &o));
    if ob != bo || tb == bo {
        return;
    }
    let rank = |k: &str| t.iter().position(|x| x == k).unwrap_or(usize::MAX);
    ours.sort_values_by(|k1, _, k2, _| rank(k1.get()).cmp(&rank(k2.get())));
}

struct Merger {
    prefer: Prefer,
    conflicts: Vec<Conflict>,
}

#[derive(Clone, Copy)]
struct KeyAt<'a> {
    base: Option<&'a dyn TableLike>,
    theirs: &'a dyn TableLike,
    path: &'a [String],
    key: &'a str,
}

impl<'a> KeyAt<'a> {
    fn dotted(&self) -> String {
        if self.path.is_empty() {
            self.key.to_string()
        } else {
            format!("{}.{}", self.path.join("."), self.key)
        }
    }

    fn below(&self) -> Vec<String> {
        let mut below = self.path.to_vec();
        below.push(self.key.to_string());
        below
    }

    fn base_item(&self) -> Option<&'a Item> {
        self.base.and_then(|t| t.get(self.key))
    }

    fn their_item(&self) -> Option<&'a Item> {
        self.theirs.get(self.key)
    }

    fn in_layer_list(&self) -> bool {
        self.path.len() == 1 && matches!(self.path[0].as_str(), "machine" | "profile")
    }
}

#[derive(Clone, Copy)]
struct ListAt<'a> {
    path: &'a str,
    repeats: bool,
}

fn keys_of(
    base: Option<&dyn TableLike>,
    ours: &dyn TableLike,
    theirs: &dyn TableLike,
) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for table in [Some(ours), Some(theirs), base].into_iter().flatten() {
        for (k, _) in table.iter() {
            if !keys.iter().any(|x| x == k) {
                keys.push(k.to_string());
            }
        }
    }
    keys
}

fn insert_shell(ours: &mut dyn TableLike, at: KeyAt) {
    let shell = match at.their_item() {
        Some(Item::Table(src)) => {
            let mut s = Table::new();
            s.set_implicit(src.is_implicit());
            *s.decor_mut() = src.decor().clone();
            Item::Table(s)
        }
        _ => Item::Table(Table::new()),
    };
    match at.theirs.get_key_value(at.key) {
        Some((key, _)) => insert_new(ours, key, shell),
        None => {
            ours.insert(at.key, shell);
        }
    }
}

fn take_theirs(ours: &mut dyn TableLike, at: KeyAt) {
    let keep_decor = value_decor(at.base, at.key) == value_decor(Some(at.theirs), at.key);
    let before = key_prefix(Some(&*ours), at.key);
    replace_with(ours, at.theirs, at.key, keep_decor);
    if at.their_item().is_some() {
        merge_key_prefix(at.base, ours, at.theirs, at.key, before);
    }
}

impl Merger {
    fn table(
        &mut self,
        base: Option<&dyn TableLike>,
        ours: &mut dyn TableLike,
        theirs: &dyn TableLike,
        path: &[String],
    ) {
        for key in keys_of(base, &*ours, theirs) {
            let at = KeyAt {
                base,
                theirs,
                path,
                key: &key,
            };
            self.key(ours, at);
        }
    }

    fn key(&mut self, ours: &mut dyn TableLike, at: KeyAt) {
        if self.layer_gone(ours, at) {
            return;
        }
        let b = at.base_item();
        if b.is_none() && ours.get(at.key).is_none() {
            if let Some((key, item)) = at.theirs.get_key_value(at.key) {
                insert_new(ours, key, fresh(item));
            }
            return;
        }
        let rel = layer_relative(at.path, at.key);
        let t = at.their_item();
        let one_lacks_it = is_table(b) && (t.is_none() || ours.get(at.key).is_none());
        if preference(&rel) && one_lacks_it {
            self.value(ours, at);
            return;
        }
        if self.sub_table(ours, at) {
            return;
        }
        let scalar = preference(&rel) && {
            let (cb, co, ct) = (
                b.map(canon_item),
                ours.get(at.key).map(canon_item),
                t.map(canon_item),
            );
            co != cb && ct != cb && co != ct
        };
        if !scalar && self.lists(ours, at, dock_list(&rel)) {
            return;
        }
        self.value(ours, at);
    }

    fn settle(&mut self, ours: &mut dyn TableLike, at: KeyAt) {
        match self.prefer {
            Prefer::Ours => {}
            Prefer::Theirs => replace_with(ours, at.theirs, at.key, false),
            Prefer::Neither => self.conflicts.push(Conflict {
                path: at.dotted(),
                ours: show(ours.get(at.key)),
                theirs: show(at.their_item()),
            }),
        }
    }

    fn layer_gone(&mut self, ours: &mut dyn TableLike, at: KeyAt) -> bool {
        let b = at.base_item();
        let whole = at.in_layer_list() || unit(&layer_relative(at.path, at.key));
        if !whole || b.and_then(Item::as_table_like).is_none() {
            return false;
        }
        let t = at.their_item();
        let o = ours.get(at.key);
        let gone_here = o.is_none() && t.is_some() && t.map(canon_item) != b.map(canon_item);
        let gone_there = t.is_none() && o.is_some() && o.map(canon_item) != b.map(canon_item);
        let both_gone = o.is_none() && t.is_none();
        if gone_here || gone_there {
            self.settle(ours, at);
            return true;
        }
        both_gone
    }

    fn sub_table(&mut self, ours: &mut dyn TableLike, at: KeyAt) -> bool {
        let (b, t) = (at.base_item(), at.their_item());
        let base_table = b.and_then(Item::as_table_like);
        let fits = |x: Option<&Item>| x.is_none() || is_table(x);
        let o = ours.get(at.key);
        let tables = (b.is_none() || base_table.is_some())
            && fits(o)
            && fits(t)
            && (is_table(o) || is_table(t));
        if !tables {
            return false;
        }
        let created = o.is_none();
        if created {
            insert_shell(ours, at);
        }
        let empty = Table::new();
        let tt: &dyn TableLike = t.and_then(Item::as_table_like).unwrap_or(&empty);
        if let Some(o) = ours.get_mut(at.key).and_then(Item::as_table_like_mut) {
            self.table(base_table, o, tt, &at.below());
        }
        if let (Some(o), Some(tt)) = (
            ours.get_mut(at.key).and_then(Item::as_table_mut),
            t.and_then(Item::as_table_like),
        ) {
            follow_order(base_table, o, tt);
        }
        let vanished = b.is_some() && (t.is_none() || created);
        let now_empty = ours
            .get(at.key)
            .and_then(Item::as_table_like)
            .map(|x| x.is_empty())
            .unwrap_or(false);
        if vanished && now_empty {
            ours.remove(at.key);
        } else if t.is_some() {
            follow_format(at.base, ours, at.theirs, at.key);
        }
        true
    }

    fn lists(&mut self, ours: &mut dyn TableLike, at: KeyAt, repeats: bool) -> bool {
        let (b, t) = (at.base_item(), at.their_item());
        let o_arr = ours.get(at.key).and_then(Item::as_array).is_some();
        let (t_arr, b_arr) = (t.and_then(Item::as_array), b.and_then(Item::as_array));
        if b_arr.is_some() && o_arr != t_arr.is_some() && self.list_gone(ours, at, repeats) {
            return true;
        }
        if !(o_arr && t_arr.is_some() && (b.is_none() || b_arr.is_some())) {
            return false;
        }
        if let (Some(o), Some(tt)) = (ours.get_mut(at.key).and_then(Item::as_array_mut), t_arr) {
            let path = at.dotted();
            self.array(
                b_arr,
                o,
                tt,
                ListAt {
                    path: &path,
                    repeats,
                },
            );
        }
        follow_format(at.base, ours, at.theirs, at.key);
        true
    }

    fn list_gone(&mut self, ours: &mut dyn TableLike, at: KeyAt, repeats: bool) -> bool {
        let (b, t) = (at.base_item(), at.their_item());
        let gone_here = ours.get(at.key).is_none();
        let gone_there = t.is_none();
        if !(gone_here || gone_there) {
            return false;
        }
        if repeats {
            let kept = if gone_here { t } else { ours.get(at.key) };
            let unchanged = kept.map(canon_item) == b.map(canon_item) || only_removed(kept, b);
            if !unchanged {
                self.settle(ours, at);
            } else if gone_there {
                ours.remove(at.key);
            }
            return true;
        }
        let b_arr = b.and_then(Item::as_array);
        if gone_here {
            let mut shell = b_arr.cloned().unwrap_or_default();
            shell.retain(|_| false);
            ours.insert(at.key, Item::Value(Value::Array(shell)));
        }
        let empty = Array::new();
        let tt = t.and_then(Item::as_array).unwrap_or(&empty);
        if let Some(o) = ours.get_mut(at.key).and_then(Item::as_array_mut) {
            let path = at.dotted();
            self.array(
                b_arr,
                o,
                tt,
                ListAt {
                    path: &path,
                    repeats,
                },
            );
        }
        if empty_list(ours.get(at.key)) {
            ours.remove(at.key);
        } else if gone_here {
            take_key_prefix(ours, at.theirs, at.key);
        }
        true
    }

    fn value(&mut self, ours: &mut dyn TableLike, at: KeyAt) {
        let (b, t) = (at.base_item(), at.their_item());
        let (cb, ct) = (b.map(canon_item), t.map(canon_item));
        let co = ours.get(at.key).map(canon_item);
        let emptied = (ours.get(at.key).is_none() && empty_list(t))
            || (t.is_none() && empty_list(ours.get(at.key)));
        if ct == cb {
            if t.is_some() {
                follow_format(at.base, ours, at.theirs, at.key);
            }
        } else if co == cb {
            take_theirs(ours, at);
        } else if co == ct {
            follow_format(at.base, ours, at.theirs, at.key);
        } else if emptied {
            ours.remove(at.key);
        } else {
            self.settle(ours, at);
        }
    }

    fn take_side(&mut self, (b, o, t): (&Side, &Side, &Side), ours: &mut Array, list: ListAt) {
        let values = match self.prefer {
            Prefer::Ours => o.elems.clone(),
            Prefer::Theirs => t.elems.clone(),
            Prefer::Neither => {
                self.conflicts.push(Conflict {
                    path: list.path.to_string(),
                    ours: "changes to entries that share a name".into(),
                    theirs: "other changes to the same list".into(),
                });
                return;
            }
        };
        let (top, tail) = frame(b, o, t);
        tomlutil::set_elements(ours, values, top, tail);
    }

    fn array(&mut self, base: Option<&Array>, ours: &mut Array, theirs: &Array, list: ListAt) {
        let empty = Array::new();
        let mut b = side(base.unwrap_or(&empty));
        let mut o = side(ours);
        let mut t = side(theirs);
        rekey(&mut [&mut b, &mut o, &mut t]);
        if o.vals == t.vals && o.looks == t.looks && o.top == t.top && o.tail == t.tail {
            return;
        }
        if o.vals == t.vals {
            let mut values = o.elems.clone();
            merge_comments_in_place(&b, &o, &t, &mut values);
            let (top, tail) = frame(&b, &o, &t);
            tomlutil::set_elements(ours, values, top, tail);
            return;
        }
        if shared_names(&[&b, &o, &t]) && o.vals != b.vals && t.vals != b.vals {
            self.take_side((&b, &o, &t), ours, list);
            return;
        }
        let mut merge = ListMerge::new(b, o, t, self.prefer, list);
        if merge.reordered_against_changes() {
            let values = match self.prefer {
                Prefer::Ours => ordered_like(&merge.b, &merge.o, &merge.t, list.repeats),
                Prefer::Theirs => ordered_like(&merge.b, &merge.t, &merge.o, list.repeats),
                Prefer::Neither => {
                    self.conflicts.push(Conflict {
                        path: list.path.to_string(),
                        ours: "the list in another order".into(),
                        theirs: "other changes to the same list".into(),
                    });
                    return;
                }
            };
            let (top, tail) = frame(&merge.b, &merge.o, &merge.t);
            tomlutil::set_elements(ours, values, top, tail);
            return;
        }
        merge.place_ours();
        merge.removed_here();
        merge.place_theirs();
        if !merge.local.is_empty() {
            self.conflicts.append(&mut merge.local);
            return;
        }
        let values = merge.values();
        let (top, tail) = frame(&merge.b, &merge.o, &merge.t);
        tomlutil::set_elements(ours, values, top, tail);
    }
}

pub fn merge3(base: &str, ours: &str, theirs: &str) -> Result<Merged> {
    merge3_with(base, ours, theirs, Prefer::Neither)
}

pub fn merge3_with(base: &str, ours: &str, theirs: &str, prefer: Prefer) -> Result<Merged> {
    if ours == theirs || base == theirs {
        return Ok(Merged {
            text: ours.to_string(),
            conflicts: Vec::new(),
        });
    }
    if base == ours {
        return Ok(Merged {
            text: theirs.to_string(),
            conflicts: Vec::new(),
        });
    }
    let base_doc: DocumentMut = base.parse().context("the common ancestor does not parse")?;
    let mut ours_doc: DocumentMut = ours.parse().context("one side does not parse")?;
    let theirs_doc: DocumentMut = theirs.parse().context("the other side does not parse")?;
    let mut merger = Merger {
        prefer,
        conflicts: Vec::new(),
    };
    merger.table(
        Some(base_doc.as_table()),
        ours_doc.as_table_mut(),
        theirs_doc.as_table(),
        &[],
    );
    let conflicts = merger.conflicts;
    follow_order(
        Some(base_doc.as_table()),
        ours_doc.as_table_mut(),
        theirs_doc.as_table(),
    );
    let (bt, ot, tt) = (
        base_doc.trailing().as_str().unwrap_or("").to_string(),
        ours_doc.trailing().as_str().unwrap_or("").to_string(),
        theirs_doc.trailing().as_str().unwrap_or("").to_string(),
    );
    let trailing = merge_prefix(&bt, &ot, &tt);
    if trailing != ot {
        ours_doc.set_trailing(trailing);
    }
    tomlutil::keep_layer_headers(&mut ours_doc);
    Ok(Merged {
        text: ours_doc.to_string(),
        conflicts,
    })
}
