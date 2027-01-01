use crate::Rng;
use heimr::merge::{merge3_with, Prefer};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
enum EV {
    S(String),
    T(String, i64),
}

impl EV {
    fn id(&self) -> String {
        match self {
            EV::S(s) => s.clone(),
            EV::T(n, _) => n.clone(),
        }
    }
    fn canon(&self) -> String {
        match self {
            EV::S(s) => format!("S:{s}"),
            EV::T(n, x) => format!("T:{n}:{x}"),
        }
    }
}

#[derive(Clone, Debug)]
struct Entry {
    v: EV,
    above: Vec<String>,
    eol: Option<String>,
}

#[derive(Clone, Debug)]
struct List {
    entries: Vec<Entry>,
    tall: bool,
    top: Option<String>,
    tail: Vec<String>,
    comma: bool,
}

#[derive(Clone, Debug)]
enum Val {
    I(i64),
    L(List),
}

#[derive(Clone, Debug)]
struct KV {
    key: String,
    val: Val,
    above: Vec<String>,
    eol: Option<String>,
}

#[derive(Clone, Debug)]
struct Tab {
    path: Vec<String>,
    above: Vec<String>,
    kvs: Vec<KV>,
}

#[derive(Clone, Debug)]
struct Doc {
    tabs: Vec<Tab>,
    trailing: Vec<String>,
    final_nl: bool,
    crlf: bool,
}

fn seg(s: &str) -> String {
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        s.into()
    } else {
        format!("\"{s}\"")
    }
}

fn render_ev(v: &EV) -> String {
    match v {
        EV::S(s) => format!("\"{s}\""),
        EV::T(n, x) => format!("{{ name = \"{n}\", x = {x} }}"),
    }
}

fn render_list(l: &List) -> String {
    let commented = l.top.is_some()
        || !l.tail.is_empty()
        || l.entries
            .iter()
            .any(|e| !e.above.is_empty() || e.eol.is_some());
    if !l.tall && !commented {
        let parts: Vec<String> = l.entries.iter().map(|e| render_ev(&e.v)).collect();
        let mut s = format!("[{}", parts.join(", "));
        if l.comma && !parts.is_empty() {
            s.push(',');
        }
        s.push(']');
        return s;
    }
    let mut s = String::from("[");
    if let Some(t) = &l.top {
        s.push_str(&format!(" # {t}"));
    }
    s.push('\n');
    let n = l.entries.len();
    for (i, e) in l.entries.iter().enumerate() {
        for a in &e.above {
            s.push_str(&format!("  # {a}\n"));
        }
        s.push_str("  ");
        s.push_str(&render_ev(&e.v));
        if i + 1 < n || l.comma {
            s.push(',');
        }
        if let Some(c) = &e.eol {
            s.push_str(&format!(" # {c}"));
        }
        s.push('\n');
    }
    for t in &l.tail {
        s.push_str(&format!("  # {t}\n"));
    }
    s.push(']');
    s
}

fn render(d: &Doc) -> String {
    let mut s = String::new();
    for (ti, t) in d.tabs.iter().enumerate() {
        if ti > 0 {
            if !s.is_empty() {
                s.push('\n');
            }
            for a in &t.above {
                s.push_str(&format!("# {a}\n"));
            }
            let p: Vec<String> = t.path.iter().map(|x| seg(x)).collect();
            s.push_str(&format!("[{}]\n", p.join(".")));
        }
        for kv in &t.kvs {
            for a in &kv.above {
                s.push_str(&format!("# {a}\n"));
            }
            let v = match &kv.val {
                Val::I(i) => i.to_string(),
                Val::L(l) => render_list(l),
            };
            s.push_str(&format!("{} = {v}", seg(&kv.key)));
            if let Some(c) = &kv.eol {
                s.push_str(&format!(" # {c}"));
            }
            s.push('\n');
        }
    }
    for t in &d.trailing {
        s.push_str(&format!("# {t}\n"));
    }
    if !d.final_nl && s.ends_with('\n') {
        s.pop();
    }
    if d.crlf {
        s = s.replace('\n', "\r\n");
    }
    s
}

const NAMES: &[&str] = &[
    "alpha",
    "Beta",
    "gamma",
    "delta",
    "eps",
    "zeta",
    "eta",
    "theta",
    "iota",
    "kappa",
    "acme/tools",
    "zed/x",
];

struct Gen {
    rng: Rng,
    counter: usize,
    allow_move: bool,
    allow_comment_on_changed: bool,
    allow_twins: bool,
    allow_empty_tables: bool,
    allow_crlf: bool,
    force_comma: bool,
    small: bool,
}

impl Gen {
    fn marker(&mut self, side: &str) -> String {
        self.counter += 1;
        format!("{side}c{}", self.counter)
    }
    fn fresh(&mut self, side: &str) -> String {
        self.counter += 1;
        format!("{side}n{}", self.counter)
    }
    fn ev(&mut self, name: String) -> EV {
        if self.rng.pct(30) {
            EV::T(name, self.rng.below(5) as i64)
        } else {
            EV::S(name)
        }
    }
    fn list(&mut self) -> List {
        let mut pool: Vec<String> = NAMES.iter().map(|s| s.to_string()).collect();
        let n = self.rng.below(6);
        let mut entries = Vec::new();
        for _ in 0..n {
            let i = self.rng.below(pool.len());
            let name = pool.remove(i);
            let v = self.ev(name);
            let mut e = Entry {
                v,
                above: vec![],
                eol: None,
            };
            if self.rng.pct(15) {
                e.above.push(self.marker("b"));
            }
            if self.rng.pct(15) {
                e.eol = Some(self.marker("b"));
            }
            entries.push(e);
        }
        if self.rng.pct(40) {
            entries.sort_by_key(|e| sort_key(&e.v.id()));
        }
        List {
            entries,
            tall: self.rng.pct(50),
            top: if self.rng.pct(10) {
                Some(self.marker("b"))
            } else {
                None
            },
            tail: if self.rng.pct(10) {
                vec![self.marker("b")]
            } else {
                vec![]
            },
            comma: self.force_comma || self.rng.pct(60),
        }
    }
    fn kv(&mut self, key: String) -> KV {
        let val = if self.rng.pct(50) {
            Val::I(self.rng.below(10) as i64)
        } else {
            Val::L(self.list())
        };
        KV {
            key,
            val,
            above: if self.rng.pct(15) {
                vec![self.marker("b")]
            } else {
                vec![]
            },
            eol: if self.rng.pct(15) {
                Some(self.marker("b"))
            } else {
                None
            },
        }
    }
    fn table(&mut self, path: Vec<String>) -> Tab {
        let n = if self.small {
            1 + self.rng.below(2)
        } else if self.allow_empty_tables {
            self.rng.below(4)
        } else {
            1 + self.rng.below(3)
        };
        let kvs = (0..n).map(|i| self.kv(format!("k{i}"))).collect();
        Tab {
            path,
            above: if self.rng.pct(15) {
                vec![self.marker("b")]
            } else {
                vec![]
            },
            kvs,
        }
    }
    fn doc(&mut self) -> Doc {
        let mut tabs = vec![];
        let mut root = self.table(vec![]);
        root.above.clear();
        tabs.push(root);
        let candidates: Vec<Vec<&str>> = vec![
            vec!["packages"],
            vec!["dock"],
            vec!["prefs", "a.b"],
            vec!["machine", "Air"],
            vec!["machine", "Pro"],
            vec!["profile", "work"],
            vec!["profile", "home"],
        ];
        for c in candidates {
            if self.rng.pct(if self.small { 20 } else { 60 }) {
                tabs.push(self.table(c.iter().map(|s| s.to_string()).collect()));
            }
        }
        Doc {
            tabs,
            trailing: if self.rng.pct(15) {
                vec![self.marker("b")]
            } else {
                vec![]
            },
            final_nl: self.rng.pct(85),
            crlf: self.allow_crlf && self.rng.pct(10),
        }
    }
}

fn sort_key(name: &str) -> String {
    name.rsplit('/').next().unwrap_or(name).to_lowercase()
}

type Claim = (Vec<String>, u8);

fn clash(a: &Claim, b: &Claim) -> bool {
    let (short, long) = if a.0.len() <= b.0.len() {
        (a, b)
    } else {
        (b, a)
    };
    if long.0[..short.0.len()] != short.0[..] {
        return false;
    }
    a.1 == 0 || b.1 == 0 || a.1 == b.1
}

struct Side<'a> {
    name: &'a str,
    doc: Doc,
    claims: Vec<Claim>,
    log: Vec<String>,
}

fn blocked(other: &[Claim], c: &Claim) -> bool {
    other.iter().any(|o| clash(o, c))
}

fn tpath(t: &Tab) -> Vec<String> {
    let mut p = vec!["T".to_string()];
    p.extend(t.path.iter().cloned());
    p
}

fn edit(g: &mut Gen, s: &mut Side, other: &[Claim]) -> bool {
    let op = g.rng.below(17);
    let side = s.name.to_string();
    let nt = s.doc.tabs.len();
    let ti = g.rng.below(nt);
    let tp = tpath(&s.doc.tabs[ti]);
    match op {
        0 | 1 => {
            let t = &s.doc.tabs[ti];
            let ks: Vec<usize> = (0..t.kvs.len())
                .filter(|&i| matches!(t.kvs[i].val, Val::I(_)))
                .collect();
            if ks.is_empty() {
                return false;
            }
            let ki = ks[g.rng.below(ks.len())];
            let mut c = tp.clone();
            c.push(t.kvs[ki].key.clone());
            let claim = (c, 1);
            if blocked(other, &claim) {
                return false;
            }
            let nv = 100 + g.rng.below(50) as i64;
            s.doc.tabs[ti].kvs[ki].val = Val::I(nv);
            s.claims.push(claim);
            s.log
                .push(format!("change scalar {:?} = {nv}", s.doc.tabs[ti].path));
            true
        }
        2 => {
            let key = g.fresh(&side);
            let mut c = tp.clone();
            c.push(key.clone());
            let claim = (c, 1);
            if blocked(other, &claim) {
                return false;
            }
            if other.iter().any(|o| o.1 == 0 && tp.starts_with(&o.0)) {
                return false;
            }
            let kv = g.kv(key.clone());
            s.doc.tabs[ti].kvs.push(kv);
            s.claims.push(claim);
            s.log
                .push(format!("add key {:?}.{key}", s.doc.tabs[ti].path));
            true
        }
        3 => {
            let t = &s.doc.tabs[ti];
            if t.kvs.is_empty() || (!g.allow_empty_tables && t.kvs.len() == 1 && ti > 0) {
                return false;
            }
            let ki = g.rng.below(t.kvs.len());
            let mut c = tp.clone();
            c.push(t.kvs[ki].key.clone());
            let claim = (c, 0);
            if blocked(other, &claim) {
                return false;
            }
            let k = s.doc.tabs[ti].kvs.remove(ki);
            s.claims.push(claim);
            s.log
                .push(format!("remove key {:?}.{}", s.doc.tabs[ti].path, k.key));
            true
        }
        4..=7 => {
            let t = &s.doc.tabs[ti];
            let ls: Vec<usize> = (0..t.kvs.len())
                .filter(|&i| matches!(t.kvs[i].val, Val::L(_)))
                .collect();
            if ls.is_empty() {
                return false;
            }
            let ki = ls[g.rng.below(ls.len())];
            let mut lp = tp.clone();
            lp.push(t.kvs[ki].key.clone());
            let key = t.kvs[ki].key.clone();
            let Val::L(list) = &mut s.doc.tabs[ti].kvs[ki].val else {
                unreachable!()
            };
            match op {
                4 => {
                    let name = g.fresh(&side);
                    let mut c = lp.clone();
                    c.push(name.clone());
                    let claim = (c, 1);
                    if blocked(other, &claim) {
                        return false;
                    }
                    let pos = g.rng.below(list.entries.len() + 1);
                    let v = g.ev(name.clone());
                    let mut e = Entry {
                        v,
                        above: vec![],
                        eol: None,
                    };
                    if g.rng.pct(30) {
                        e.above.push(g.marker(&side));
                    }
                    if g.rng.pct(30) {
                        e.eol = Some(g.marker(&side));
                    }
                    list.entries.insert(pos, e);
                    s.claims.push(claim);
                    s.log.push(format!("add entry {name} to {key} at {pos}"));
                }
                5 => {
                    if list.entries.is_empty() {
                        return false;
                    }
                    let i = g.rng.below(list.entries.len());
                    let mut c = lp.clone();
                    c.push(list.entries[i].v.id());
                    let claim = (c, 0);
                    if blocked(other, &claim) {
                        return false;
                    }
                    let e = list.entries.remove(i);
                    s.claims.push(claim);
                    s.log.push(format!("remove entry {} from {key}", e.v.id()));
                }
                6 => {
                    if list.entries.is_empty() {
                        return false;
                    }
                    let i = g.rng.below(list.entries.len());
                    let mut c = lp.clone();
                    c.push(list.entries[i].v.id());
                    let claim = (c, 1);
                    if blocked(other, &claim) {
                        return false;
                    }
                    if !g.allow_comment_on_changed && blocked(other, &(claim.0.clone(), 2)) {
                        return false;
                    }
                    let nv = match &list.entries[i].v {
                        EV::S(n) => EV::T(n.clone(), 7),
                        EV::T(n, x) => EV::T(n.clone(), x + 10),
                    };
                    list.entries[i].v = nv;
                    s.claims.push(claim);
                    s.log
                        .push(format!("change entry {} in {key}", list.entries[i].v.id()));
                }
                _ => {
                    if list.entries.is_empty() {
                        return false;
                    }
                    let i = g.rng.below(list.entries.len());
                    let mut c = lp.clone();
                    c.push(list.entries[i].v.id());
                    let claim = (c, 2);
                    if blocked(other, &claim) {
                        return false;
                    }
                    if !g.allow_comment_on_changed {
                        let vclaim = (claim.0.clone(), 1);
                        if blocked(other, &vclaim) {
                            return false;
                        }
                        if other.iter().any(|o| o.0 == lp && o.1 == 1) {
                            return false;
                        }
                    }
                    let m = g.marker(&side);
                    if g.rng.pct(50) {
                        list.entries[i].above.push(m.clone());
                    } else if list.entries[i].eol.is_none() {
                        list.entries[i].eol = Some(m.clone());
                    } else {
                        return false;
                    }
                    s.claims.push(claim);
                    s.log.push(format!(
                        "comment {m} on entry {} in {key}",
                        list.entries[i].v.id()
                    ));
                }
            }
            true
        }
        8 => {
            let t = &s.doc.tabs[ti];
            if t.kvs.is_empty() {
                return false;
            }
            let ki = g.rng.below(t.kvs.len());
            let mut c = tp.clone();
            c.push(t.kvs[ki].key.clone());
            c.push("#key".into());
            let claim = (c, 2);
            if blocked(other, &claim) {
                return false;
            }
            let m = g.marker(&side);
            s.doc.tabs[ti].kvs[ki].above.push(m.clone());
            s.claims.push(claim);
            s.log.push(format!(
                "comment {m} above key {:?}.{}",
                s.doc.tabs[ti].path, s.doc.tabs[ti].kvs[ki].key
            ));
            true
        }
        9 => {
            if ti == 0 {
                return false;
            }
            let mut c = tp.clone();
            c.push("#tab".into());
            let claim = (c, 2);
            if blocked(other, &claim) {
                return false;
            }
            let m = g.marker(&side);
            s.doc.tabs[ti].above.push(m.clone());
            s.claims.push(claim);
            s.log
                .push(format!("comment {m} above table {:?}", s.doc.tabs[ti].path));
            true
        }
        10 => {
            let t = &s.doc.tabs[ti];
            let ls: Vec<usize> = (0..t.kvs.len())
                .filter(|&i| matches!(t.kvs[i].val, Val::L(_)))
                .collect();
            if ls.is_empty() {
                return false;
            }
            let ki = ls[g.rng.below(ls.len())];
            let mut c = tp.clone();
            c.push(t.kvs[ki].key.clone());
            c.push("#frame".into());
            let claim = (c, 2);
            if blocked(other, &claim) {
                return false;
            }
            let m = g.marker(&side);
            let Val::L(list) = &mut s.doc.tabs[ti].kvs[ki].val else {
                unreachable!()
            };
            if g.rng.pct(50) && list.top.is_none() {
                list.top = Some(m.clone());
            } else {
                list.tail.push(m.clone());
            }
            s.claims.push(claim);
            s.log.push(format!("frame comment {m}"));
            true
        }
        11 => {
            let claim = (vec!["#doc".to_string()], 2);
            if blocked(other, &claim) {
                return false;
            }
            let m = g.marker(&side);
            s.doc.trailing.push(m.clone());
            s.claims.push(claim);
            s.log.push(format!("trailing comment {m}"));
            true
        }
        12 => {
            if !g.allow_move {
                return false;
            }
            let t = &s.doc.tabs[ti];
            let ls: Vec<usize> = (0..t.kvs.len())
                .filter(|&i| matches!(t.kvs[i].val, Val::L(_)))
                .collect();
            if ls.is_empty() {
                return false;
            }
            let ki = ls[g.rng.below(ls.len())];
            let mut lp = tp.clone();
            lp.push(t.kvs[ki].key.clone());
            let claim = (lp.clone(), 1);
            if blocked(other, &claim) {
                return false;
            }
            if !g.allow_comment_on_changed
                && other
                    .iter()
                    .any(|o| o.0.starts_with(&lp) && o.1 == 2 && o.0.len() == lp.len() + 1)
            {
                return false;
            }
            let Val::L(list) = &mut s.doc.tabs[ti].kvs[ki].val else {
                unreachable!()
            };
            if list.entries.len() < 2 {
                return false;
            }
            let from = g.rng.below(list.entries.len());
            let e = list.entries.remove(from);
            let mut to = g.rng.below(list.entries.len() + 1);
            if to == from {
                to = (to + 1) % (list.entries.len() + 1);
            }
            list.entries.insert(to, e);
            s.claims.push(claim);
            s.log.push(format!("move entry {from}->{to}"));
            true
        }
        13 => {
            let group = ["machine", "profile", "prefs", "apps"][g.rng.below(4)];
            let name = g.fresh(&side);
            let path = vec![group.to_string(), name.clone()];
            let mut t = g.table(path.clone());
            if !g.allow_empty_tables && t.kvs.is_empty() {
                t.kvs.push(g.kv("k0".into()));
            }
            let claim = (tpath(&t), 1);
            let pos = 1 + g.rng.below(s.doc.tabs.len());
            s.doc.tabs.insert(pos.min(s.doc.tabs.len()), t);
            s.claims.push(claim);
            s.log.push(format!("add table {path:?}"));
            true
        }
        14 => {
            if ti == 0 {
                return false;
            }
            let claim = (tp.clone(), 0);
            if blocked(other, &claim) {
                return false;
            }
            let path = s.doc.tabs[ti].path.clone();
            s.doc.tabs.retain(|t| !t.path.starts_with(&path));
            s.claims.push(claim);
            s.log.push(format!("remove table {path:?}"));
            true
        }
        15 => {
            let t = &s.doc.tabs[ti];
            let ls: Vec<usize> = (0..t.kvs.len())
                .filter(|&i| matches!(t.kvs[i].val, Val::L(_)))
                .collect();
            if ls.is_empty() {
                return false;
            }
            let ki = ls[g.rng.below(ls.len())];
            let mut c = tp.clone();
            c.push(t.kvs[ki].key.clone());
            c.push("#fmt".into());
            let claim = (c, 2);
            if blocked(other, &claim) {
                return false;
            }
            let Val::L(list) = &mut s.doc.tabs[ti].kvs[ki].val else {
                unreachable!()
            };
            list.tall = !list.tall;
            list.comma = g.force_comma || !list.comma;
            s.claims.push(claim);
            s.log.push("reformat list".to_string());
            true
        }
        _ => {
            let key = g.fresh(&side);
            let mut c = tp.clone();
            c.push(key.clone());
            if other.iter().any(|o| o.1 == 0 && tp.starts_with(&o.0)) {
                return false;
            }
            let mut l = g.list();
            for e in &mut l.entries {
                let n = g.fresh(&side);
                e.v = match &e.v {
                    EV::S(_) => EV::S(n),
                    EV::T(_, x) => EV::T(n, *x),
                };
            }
            s.doc.tabs[ti].kvs.push(KV {
                key: key.clone(),
                val: Val::L(l),
                above: vec![],
                eol: None,
            });
            s.claims.push((c, 1));
            s.log.push(format!("add list key {key}"));
            true
        }
    }
}

#[derive(Default, Debug, PartialEq)]
struct Flat {
    tables: BTreeSet<Vec<String>>,
    scalars: BTreeMap<(Vec<String>, String), i64>,
    lists: BTreeMap<(Vec<String>, String), BTreeMap<String, String>>,
}

fn flat(d: &Doc) -> Flat {
    let mut f = Flat::default();
    for t in &d.tabs {
        f.tables.insert(t.path.clone());
        for kv in &t.kvs {
            match &kv.val {
                Val::I(i) => {
                    f.scalars.insert((t.path.clone(), kv.key.clone()), *i);
                }
                Val::L(l) => {
                    f.lists.insert(
                        (t.path.clone(), kv.key.clone()),
                        l.entries.iter().map(|e| (e.v.id(), e.v.canon())).collect(),
                    );
                }
            }
        }
    }
    f
}

fn comments(d: &Doc) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for t in &d.tabs {
        out.extend(t.above.iter().cloned());
        for kv in &t.kvs {
            out.extend(kv.above.iter().cloned());
            out.extend(kv.eol.iter().cloned());
            if let Val::L(l) = &kv.val {
                out.extend(l.top.iter().cloned());
                out.extend(l.tail.iter().cloned());
                for e in &l.entries {
                    out.extend(e.above.iter().cloned());
                    out.extend(e.eol.iter().cloned());
                }
            }
        }
    }
    out.extend(d.trailing.iter().cloned());
    out
}

fn three<T: Clone + PartialEq>(b: Option<&T>, o: Option<&T>, t: Option<&T>) -> Option<T> {
    if o != b {
        o.cloned()
    } else {
        t.cloned()
    }
}

fn expected(b: &Flat, o: &Flat, t: &Flat) -> Flat {
    let mut f = Flat::default();
    let all_tables: BTreeSet<Vec<String>> = b
        .tables
        .iter()
        .chain(&o.tables)
        .chain(&t.tables)
        .cloned()
        .collect();
    for p in all_tables {
        let (ib, io, it) = (
            b.tables.contains(&p),
            o.tables.contains(&p),
            t.tables.contains(&p),
        );
        let keep = if ib { io && it } else { io || it };
        if keep {
            f.tables.insert(p);
        }
    }
    let keys: BTreeSet<(Vec<String>, String)> = b
        .scalars
        .keys()
        .chain(o.scalars.keys())
        .chain(t.scalars.keys())
        .cloned()
        .collect();
    for k in keys {
        if let Some(v) = three(b.scalars.get(&k), o.scalars.get(&k), t.scalars.get(&k)) {
            f.scalars.insert(k, v);
        }
    }
    let keys: BTreeSet<(Vec<String>, String)> = b
        .lists
        .keys()
        .chain(o.lists.keys())
        .chain(t.lists.keys())
        .cloned()
        .collect();
    for k in keys {
        let (lb, lo, lt) = (b.lists.get(&k), o.lists.get(&k), t.lists.get(&k));
        let present = match lb {
            Some(_) => lo.is_some() && lt.is_some(),
            None => lo.is_some() || lt.is_some(),
        };
        if !present {
            continue;
        }
        let empty = BTreeMap::new();
        let (lb, lo, lt) = (
            lb.unwrap_or(&empty),
            lo.unwrap_or(&empty),
            lt.unwrap_or(&empty),
        );
        let ids: BTreeSet<&String> = lb.keys().chain(lo.keys()).chain(lt.keys()).collect();
        let mut m = BTreeMap::new();
        for id in ids {
            if let Some(v) = three(lb.get(id), lo.get(id), lt.get(id)) {
                m.insert(id.clone(), v);
            }
        }
        f.lists.insert(k, m);
    }
    f
}

fn actual(text: &str) -> Result<Flat, String> {
    let v: toml::Value = text.parse().map_err(|e| format!("{e}"))?;
    let mut f = Flat::default();
    fn walk(v: &toml::value::Table, path: &mut Vec<String>, f: &mut Flat) {
        f.tables.insert(path.clone());
        for (k, x) in v {
            match x {
                toml::Value::Integer(i) => {
                    f.scalars.insert((path.clone(), k.clone()), *i);
                }
                toml::Value::Array(a) => {
                    let mut m = BTreeMap::new();
                    for e in a {
                        match e {
                            toml::Value::String(s) => {
                                m.insert(s.clone(), format!("S:{s}"));
                            }
                            toml::Value::Table(t) => {
                                let n = t
                                    .get("name")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("?")
                                    .to_string();
                                let xx = t.get("x").and_then(|x| x.as_integer()).unwrap_or(-1);
                                m.insert(n.clone(), format!("T:{n}:{xx}"));
                            }
                            _ => {}
                        }
                    }
                    f.lists.insert((path.clone(), k.clone()), m);
                }
                toml::Value::Table(t) => {
                    path.push(k.clone());
                    walk(t, path, f);
                    path.pop();
                }
                _ => {}
            }
        }
    }
    let t = v.as_table().unwrap();
    walk(t, &mut vec![], &mut f);
    Ok(f)
}

fn check_tables(exp: &Flat, got: &Flat) -> Vec<String> {
    let mut problems = vec![];
    for p in &exp.tables {
        if !got.tables.contains(p) {
            problems.push(format!("table {p:?} missing"));
        }
    }
    for p in &got.tables {
        if !exp.tables.contains(p) {
            let parent_of_expected = exp
                .tables
                .iter()
                .any(|e| e.starts_with(p) && e.len() > p.len())
                || exp.scalars.keys().any(|(e, _)| e.starts_with(p))
                || exp.lists.keys().any(|(e, _)| e.starts_with(p));
            if !parent_of_expected {
                problems.push(format!("table {p:?} should be gone"));
            }
        }
    }
    problems
}

fn compare(exp: &Flat, got: &Flat) -> Vec<String> {
    let mut problems = check_tables(exp, got);
    if exp.scalars != got.scalars {
        for (k, v) in &exp.scalars {
            if got.scalars.get(k) != Some(v) {
                problems.push(format!(
                    "scalar {k:?}: want {v}, received {:?}",
                    got.scalars.get(k)
                ));
            }
        }
        for (k, v) in &got.scalars {
            if !exp.scalars.contains_key(k) {
                problems.push(format!("scalar {k:?}: want nothing, received {v}"));
            }
        }
    }
    for (k, v) in &exp.lists {
        match got.lists.get(k) {
            None => {
                if !v.is_empty() {
                    problems.push(format!("list {k:?} missing"));
                }
            }
            Some(g) if g != v => problems.push(format!("list {k:?}: want {v:?}, received {g:?}")),
            _ => {}
        }
    }
    for (k, g) in &got.lists {
        if !exp.lists.contains_key(k) && !g.is_empty() {
            problems.push(format!("list {k:?} should be gone, received {g:?}"));
        }
    }
    problems
}

fn check_comments(
    text: &str,
    b: &BTreeSet<String>,
    o: &BTreeSet<String>,
    t: &BTreeSet<String>,
) -> Vec<String> {
    let mut problems = vec![];
    let all: BTreeSet<&String> = b.iter().chain(o).chain(t).collect();
    for m in all {
        let want = if b.contains(m) {
            o.contains(m) && t.contains(m)
        } else {
            o.contains(m) || t.contains(m)
        };
        let n = text.matches(&format!("# {m}\n")).count()
            + text.matches(&format!("# {m}\r\n")).count()
            + if text.ends_with(&format!("# {m}")) {
                1
            } else {
                0
            };
        let n2 = text.matches(&format!("# {m} ")).count();
        let n = n + n2;
        if want && n != 1 {
            problems.push(format!("comment {m} appears {n} times, want once"));
        }
        if !want && n != 0 {
            problems.push(format!("comment {m} appears {n} times, want none"));
        }
    }
    problems
}

struct Report {
    kinds: BTreeMap<String, (usize, String)>,
}

impl Report {
    fn add(&mut self, kind: &str, example: String) {
        let e = self
            .kinds
            .entry(kind.to_string())
            .or_insert((0, String::new()));
        e.0 += 1;
        if e.1.is_empty() || example.len() < e.1.len() {
            e.1 = example;
        }
    }
}

fn run(seed: u64, iterations: usize, g_opts: impl Fn(&mut Gen)) -> Report {
    let mut rep = Report {
        kinds: BTreeMap::new(),
    };
    let mut g = Gen {
        rng: Rng(seed),
        counter: 0,
        allow_move: false,
        allow_comment_on_changed: false,
        allow_twins: false,
        allow_empty_tables: false,
        allow_crlf: false,
        force_comma: false,
        small: false,
    };
    g_opts(&mut g);
    for _ in 0..iterations {
        let base = g.doc();
        let mut a = Side {
            name: "o",
            doc: base.clone(),
            claims: vec![],
            log: vec![],
        };
        let mut b = Side {
            name: "t",
            doc: base.clone(),
            claims: vec![],
            log: vec![],
        };
        let mut twin = String::new();
        if g.allow_twins && g.rng.pct(60) {
            let save = g.rng.0;
            let c = g.counter;
            let (na0, nb0) = (a.name, b.name);
            a.name = "w";
            b.name = "w";
            if edit(&mut g, &mut a, &[]) {
                g.rng.0 = save;
                g.counter = c;
                edit(&mut g, &mut b, &[]);
                twin = a.log[0].clone();
            }
            a.name = na0;
            b.name = nb0;
        }
        let na = 1 + g.rng.below(3) + a.log.len();
        let nb = 1 + g.rng.below(3) + b.log.len();
        let mut tries = 0;
        while a.log.len() < na && tries < 50 {
            let other = b.claims.clone();
            edit(&mut g, &mut a, &other);
            tries += 1;
        }
        tries = 0;
        while b.log.len() < nb && tries < 50 {
            let other = a.claims.clone();
            edit(&mut g, &mut b, &other);
            tries += 1;
        }
        let (bt, ot, tt) = (render(&base), render(&a.doc), render(&b.doc));
        let exp = expected(&flat(&base), &flat(&a.doc), &flat(&b.doc));
        let (cb, co, ct) = (comments(&base), comments(&a.doc), comments(&b.doc));
        for (label, x, y, px) in [
            ("o/t", &ot, &tt, Prefer::Neither),
            ("t/o", &tt, &ot, Prefer::Neither),
            ("o/t prefer ours", &ot, &tt, Prefer::Ours),
            ("o/t prefer theirs", &ot, &tt, Prefer::Theirs),
        ] {
            let example = format!(
                "[{label}] twin {twin:?} ours ops {:?} theirs ops {:?}\n--- base\n{bt}\n--- ours\n{x}\n--- theirs\n{y}\n",
                if label.starts_with("o") { &a.log } else { &b.log },
                if label.starts_with("o") { &b.log } else { &a.log }
            );
            let m = match merge3_with(&bt, x, y, px) {
                Ok(m) => m,
                Err(e) => {
                    rep.add("merge error", format!("{example}error {e:#}"));
                    continue;
                }
            };
            if !m.conflicts.is_empty() {
                rep.add(
                    &format!("unexpected conflict {label}"),
                    format!("{example}--- conflicts {:?}", m.conflicts),
                );
                continue;
            }
            let got = match actual(&m.text) {
                Ok(f) => f,
                Err(e) => {
                    rep.add(
                        "does not parse",
                        format!("{example}--- merged\n{}\n{e}", m.text),
                    );
                    continue;
                }
            };
            let probs = compare(&exp, &got);
            for p in &probs {
                let kind = p
                    .split(':')
                    .next()
                    .unwrap_or(p)
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_string();
                let kind = if p.contains("missing") {
                    format!("{kind} missing")
                } else if p.contains("gone") {
                    format!("{kind} not gone")
                } else {
                    format!("{kind} value")
                };
                rep.add(
                    &format!("{kind} {}", &label[..3]),
                    format!("{example}--- merged\n{}\n--- problem {p}", m.text),
                );
            }
            let (cmt_a, cmt_b) = if label.starts_with("o") {
                (&co, &ct)
            } else {
                (&ct, &co)
            };
            for p in check_comments(&m.text, &cb, cmt_a, cmt_b) {
                let kind = if p.contains("want once") && p.contains("0 times") {
                    "comment lost"
                } else if p.contains("want none") {
                    "comment revived"
                } else {
                    "comment duplicated"
                };
                rep.add(
                    &format!("{kind} {}", &label[..3]),
                    format!("{example}--- merged\n{}\n--- problem {p}", m.text),
                );
            }
        }
    }
    rep
}

fn assert_clean(rep: &Report) {
    let bad: Vec<String> = rep
        .kinds
        .iter()
        .map(|(k, (n, ex))| format!("##### {k}: {n}\n{ex}\n"))
        .collect();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

fn cases(full: usize) -> usize {
    std::env::var("MERGE_CASES")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|n| n.min(full))
        .unwrap_or(full / 10)
}

#[test]
fn fuzz_disjoint_basic() {
    let rep = run(0x9e3779b97f4a7c15, cases(3000), |_| {});
    assert_clean(&rep);
}

#[test]
fn fuzz_disjoint_commas() {
    let rep = run(0x9e3779b97f4a7c15, cases(5000), |g| g.force_comma = true);
    assert_clean(&rep);
}

#[test]
fn fuzz_disjoint_empty_tables() {
    let rep = run(0x1234567, cases(3000), |g| {
        g.allow_empty_tables = true;
        g.force_comma = true;
    });
    assert_clean(&rep);
}

fn entry_forms(keys: &[(&str, i64)], who: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (above, behind) in [(false, false), (true, false), (false, true)] {
        let above = |on: bool| (on && above).then(|| format!("# above {who}\n"));
        let behind = |on: bool| (on && behind).then(|| format!(" # behind {who}"));
        let part = |text: Option<String>| text.unwrap_or_default();
        let fields: Vec<String> = keys.iter().map(|(k, v)| format!("{k} = {v}")).collect();
        out.push(format!(
            "[defaults]\n{}\"com.x\" = {{ {} }}{}\n",
            part(above(true)),
            fields.join(", "),
            part(behind(true))
        ));
        for header in ["", "[defaults]\n"] {
            let (head, lead) = match header {
                "" => (format!("{}[defaults.\"com.x\"]\n", part(above(true))), ""),
                h => (h.to_string(), "\"com.x\"."),
            };
            let lines = fields.iter().enumerate().map(|(i, f)| {
                format!("{}{lead}{f}{}\n", part(above(i == 0)), part(behind(i == 0)))
            });
            out.push(format!("{head}{}", lines.collect::<String>()));
        }
    }
    out
}

fn sides(who: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    for keys in [&[("k", 1)][..], &[("k", 2)], &[("k", 1), ("z", 2)]] {
        out.extend(entry_forms(keys, who));
    }
    out
}

#[test]
fn every_mix_of_inline_and_section_loads_and_prefer_settles() {
    let mut bases = entry_forms(&[("k", 1)], "base");
    bases.push(String::new());
    for base in &bases {
        for ours in sides("ours").iter().chain(&sides("base")) {
            for theirs in sides("theirs").iter().chain(&sides("base")) {
                let told = |text: &str| format!("{base}---\n{ours}---\n{theirs}---\n{text}");
                let read = |prefer| {
                    let m = merge3_with(base, ours, theirs, prefer).unwrap();
                    let table: Result<toml::Table, _> = toml::from_str(&m.text);
                    (
                        table.unwrap_or_else(|e| panic!("{e}\n{}", told(&m.text))),
                        m,
                    )
                };
                let (plain, m) = read(Prefer::Neither);
                for prefer in [Prefer::Ours, Prefer::Theirs] {
                    let (table, settled) = read(prefer);
                    assert!(settled.conflicts.is_empty(), "{}", told(&settled.text));
                    assert!(
                        !m.conflicts.is_empty() || table == plain,
                        "{}",
                        told(&m.text)
                    );
                }
            }
        }
    }
}

#[test]
fn fuzz_disjoint_moves() {
    let rep = run(0xabcdef, cases(5000), |g| {
        g.allow_move = true;
        g.force_comma = true;
    });
    assert_clean(&rep);
}

#[test]
fn fuzz_disjoint_comments_on_changed() {
    let rep = run(0x5555, cases(5000), |g| {
        g.allow_comment_on_changed = true;
        g.force_comma = true;
    });
    assert_clean(&rep);
}

#[test]
fn fuzz_crlf() {
    let rep = run(0x777, cases(5000), |g| {
        g.allow_crlf = true;
        g.force_comma = true;
    });
    assert_clean(&rep);
}

fn chaos(seed: u64, iterations: usize, g_opts: impl Fn(&mut Gen)) -> Report {
    let mut rep = Report {
        kinds: BTreeMap::new(),
    };
    let mut g = Gen {
        rng: Rng(seed),
        counter: 0,
        allow_move: true,
        allow_comment_on_changed: true,
        allow_twins: false,
        allow_empty_tables: true,
        allow_crlf: false,
        force_comma: true,
        small: false,
    };
    g_opts(&mut g);
    for _ in 0..iterations {
        let base = g.doc();
        let mut a = Side {
            name: "o",
            doc: base.clone(),
            claims: vec![],
            log: vec![],
        };
        let mut b = Side {
            name: "t",
            doc: base.clone(),
            claims: vec![],
            log: vec![],
        };
        if g.rng.pct(30) {
            let save = g.rng.0;
            let c = g.counter;
            edit(&mut g, &mut a, &[]);
            g.rng.0 = save;
            g.counter = c;
            edit(&mut g, &mut b, &[]);
        }
        let na = 1 + g.rng.below(if g.small { 5 } else { 3 });
        let nb = 1 + g.rng.below(if g.small { 5 } else { 3 });
        for _ in 0..na {
            edit(&mut g, &mut a, &[]);
        }
        for _ in 0..nb {
            edit(&mut g, &mut b, &[]);
        }
        let (bt, ot, tt) = (render(&base), render(&a.doc), render(&b.doc));
        let ex = format!(
            "ours ops {:?} theirs ops {:?}\n--- base\n{bt}\n--- ours\n{ot}\n--- theirs\n{tt}\n",
            a.log, b.log
        );
        let m1 = merge3_with(&bt, &ot, &tt, Prefer::Neither);
        let m2 = merge3_with(&bt, &tt, &ot, Prefer::Neither);
        let (m1, m2) = match (m1, m2) {
            (Ok(x), Ok(y)) => (x, y),
            (x, y) => {
                rep.add("merge error", format!("{ex}{:?} {:?}", x.err(), y.err()));
                continue;
            }
        };
        for (label, m) in [("o/t", &m1), ("t/o", &m2)] {
            if m.conflicts.is_empty() {
                if let Err(e) = actual(&m.text) {
                    rep.add(
                        &format!("does not parse {label}"),
                        format!("{ex}--- merged\n{}\n{e}", m.text),
                    );
                }
            }
        }
        let c1: BTreeSet<String> = m1.conflicts.iter().map(|c| c.path.clone()).collect();
        let c2: BTreeSet<String> = m2.conflicts.iter().map(|c| c.path.clone()).collect();
        if c1 != c2 {
            rep.add(
                "asymmetric conflicts",
                format!(
                    "{ex}--- o/t {:?}\n--- t/o {:?}\n--- merged o/t\n{}\n--- merged t/o\n{}",
                    m1.conflicts, m2.conflicts, m1.text, m2.text
                ),
            );
        } else if c1.is_empty() {
            if let (Ok(f1), Ok(f2)) = (actual(&m1.text), actual(&m2.text)) {
                if f1 != f2 {
                    let mut diff = vec![];
                    for (k, v) in &f1.lists {
                        if f2.lists.get(k) != Some(v) {
                            diff.push(format!("list {k:?}: {v:?} vs {:?}", f2.lists.get(k)));
                        }
                    }
                    for (k, v) in &f1.scalars {
                        if f2.scalars.get(k) != Some(v) {
                            diff.push(format!("scalar {k:?}: {v:?} vs {:?}", f2.scalars.get(k)));
                        }
                    }
                    for k in f1.tables.symmetric_difference(&f2.tables) {
                        diff.push(format!("table {k:?}"));
                    }
                    rep.add(
                        "asymmetric result",
                        format!(
                            "{ex}--- merged o/t\n{}\n--- merged t/o\n{}\n--- diff {:?}",
                            m1.text, m2.text, diff
                        ),
                    );
                }
            }
        }
        for (label, p) in [("ours", Prefer::Ours), ("theirs", Prefer::Theirs)] {
            match merge3_with(&bt, &ot, &tt, p) {
                Ok(m) => {
                    if !m.conflicts.is_empty() {
                        rep.add(
                            &format!("prefer {label} leaves conflicts"),
                            format!("{ex}--- {:?}", m.conflicts),
                        );
                    } else if let Err(e) = actual(&m.text) {
                        rep.add(
                            &format!("prefer {label} does not parse"),
                            format!("{ex}--- merged\n{}\n{e}", m.text),
                        );
                    }
                }
                Err(e) => rep.add("prefer error", format!("{ex}{e:#}")),
            }
        }
        for (x, y) in [(&bt, &ot), (&bt, &tt)] {
            let m = merge3_with(x, x, y, Prefer::Neither).unwrap();
            if m.text != **y {
                rep.add("identity x,x,y", ex.clone());
            }
            let m = merge3_with(x, y, x, Prefer::Neither).unwrap();
            if m.text != **y {
                rep.add("identity x,y,x", ex.clone());
            }
            let m = merge3_with(x, y, y, Prefer::Neither).unwrap();
            if m.text != **y {
                rep.add("identity x,y,y", ex.clone());
            }
        }
    }
    rep
}

#[test]
fn fuzz_chaos() {
    let rep = chaos(0xfeedbeef, cases(6000), |_| {});
    assert_clean(&rep);
}

#[test]
fn fuzz_twins() {
    let rep = run(0x31337, cases(6000), |g| {
        g.allow_twins = true;
        g.force_comma = true;
    });
    assert_clean(&rep);
}

#[test]
fn fuzz_chaos_small() {
    for seed in [1u64, 2, 3, 4, 5] {
        let rep = chaos(0xdead0000 + seed, cases(8000), |g| g.small = true);
        assert_clean(&rep);
    }
}
