use crate::tomlutil::Layer;
use std::ops::ControlFlow;

pub fn chain(profiles: &[String], machine: &str) -> Vec<Layer> {
    let mut seen = std::collections::HashSet::new();
    let mut last: Vec<Layer> = profiles
        .iter()
        .rev()
        .filter(|p| seen.insert(p.as_str()))
        .map(|p| Layer::Profile(p.clone()))
        .collect();
    last.reverse();
    let mut v = vec![Layer::Shared];
    v.append(&mut last);
    v.push(Layer::Machine(machine.to_string()));
    v
}

pub fn rank(chain: &[Layer], layer: &Layer) -> Option<usize> {
    chain.iter().position(|l| l == layer)
}

pub fn above(chain: &[Layer], layer: &Layer) -> Vec<Layer> {
    match rank(chain, layer) {
        Some(r) => chain[r + 1..].to_vec(),
        None => Vec::new(),
    }
}

pub fn below(chain: &[Layer], layer: &Layer) -> Vec<Layer> {
    match rank(chain, layer) {
        Some(r) => chain[..r].to_vec(),
        None => Vec::new(),
    }
}

pub fn through(chain: &[Layer], layer: &Layer) -> Option<Vec<Layer>> {
    rank(chain, layer).map(|r| chain[..=r].to_vec())
}

pub fn deciding(chain: &[Layer], defines: &dyn Fn(&Layer) -> bool) -> Option<Layer> {
    chain.iter().rev().find(|l| defines(l)).cloned()
}

#[derive(Debug, Default, Clone)]
pub struct Cleared {
    pub gone: Vec<String>,
    pub kept: Vec<String>,
    pub shielded: Vec<String>,
    pub follow: Vec<String>,
    pub decides: bool,
}

pub type Resolved = Option<Vec<Option<String>>>;

pub fn clear(
    candidates: &[Layer],
    others: &[(String, bool)],
    resolve: &dyn Fn(&[Layer]) -> Resolved,
) -> (Vec<Layer>, Cleared) {
    if candidates.is_empty() {
        return (Vec::new(), Cleared::default());
    }
    let run = Clearing::new(candidates, others, resolve);
    let mut gone: Vec<Layer> = Vec::new();
    let (kept, shielded) = loop {
        if let ControlFlow::Break(settled) = run.round(&mut gone) {
            break settled;
        }
    };
    let (mine, after) = mine_and_others(resolve, &gone);
    let out = Cleared {
        gone: candidates
            .iter()
            .filter(|l| gone.contains(l))
            .map(Layer::label)
            .collect(),
        decides: !kept.is_empty() && mine != run.captured,
        follow: run.follow(&after),
        kept,
        shielded,
    };
    (gone, out)
}

struct Clearing<'a> {
    candidates: &'a [Layer],
    others: &'a [(String, bool)],
    resolve: &'a dyn Fn(&[Layer]) -> Resolved,
    captured: Option<String>,
    before: Resolved,
}

impl<'a> Clearing<'a> {
    fn new(
        candidates: &'a [Layer],
        others: &'a [(String, bool)],
        resolve: &'a dyn Fn(&[Layer]) -> Resolved,
    ) -> Self {
        let (captured, _) = mine_and_others(resolve, candidates);
        let (_, before) = mine_and_others(resolve, &[]);
        Clearing {
            candidates,
            others,
            resolve,
            captured,
            before,
        }
    }

    fn safe(&self, after: &Resolved) -> bool {
        match (&self.before, after) {
            (Some(b), Some(a)) => self
                .others
                .iter()
                .enumerate()
                .all(|(i, (_, uses))| a[i] == b[i] || (*uses && a[i] == self.captured)),
            _ => false,
        }
    }

    fn round(&self, gone: &mut Vec<Layer>) -> ControlFlow<(Vec<String>, Vec<String>)> {
        let mut kept = Vec::new();
        let mut shielded = Vec::new();
        let mut progress = false;
        for l in self.candidates {
            if gone.contains(l) {
                continue;
            }
            let mut trial = gone.clone();
            trial.push(l.clone());
            let (mine, after) = mine_and_others(self.resolve, &trial);
            let safe = self.safe(&after);
            let lands = kept.is_empty() || mine == self.captured;
            if safe && lands {
                gone.push(l.clone());
                progress = true;
            } else if safe {
                shielded.push(l.label());
            } else {
                kept.push(l.label());
            }
        }
        if progress {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break((kept, shielded))
        }
    }

    fn follow(&self, after: &Resolved) -> Vec<String> {
        let (Some(b), Some(a)) = (&self.before, after) else {
            return Vec::new();
        };
        self.others
            .iter()
            .enumerate()
            .filter(|(i, (_, uses))| *uses && a[*i] != b[*i] && a[*i] == self.captured)
            .map(|(_, (name, _))| name.clone())
            .collect()
    }
}

fn mine_and_others(
    resolve: &dyn Fn(&[Layer]) -> Resolved,
    stripped: &[Layer],
) -> (Option<String>, Resolved) {
    match resolve(stripped) {
        Some(mut values) if !values.is_empty() => {
            let mine = values.remove(0);
            (mine, Some(values))
        }
        _ => (None, None),
    }
}
