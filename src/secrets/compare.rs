use crate::output::n;
use crate::secrets::lookup::is_an_edit;
use crate::secrets::template::{Line, LARGEST_COPY, LINE_ENDS, MOST_PLACES};
use std::collections::HashSet;

const AROUND: usize = 3;
const MOST_CELLS: usize = 4_000_000;

#[derive(Debug, PartialEq, Eq)]
pub enum Difference {
    TooLarge,
    Same,
    Lines(Vec<String>),
}

fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive(LINE_ENDS).collect()
}

fn known_lines<'c>(copy: &[&'c str], mac: &str) -> Vec<Option<&'c str>> {
    let mut plain: HashSet<&str> = HashSet::new();
    let mut patterns: Vec<(&str, Line)> = Vec::new();
    for text in copy {
        match Line::parse(text) {
            Ok(line) if line.is_plain() => {
                plain.insert(text);
            }
            Ok(line) if patterns.len() < MOST_PLACES => patterns.push((text, line)),
            _ => {}
        }
    }
    lines(mac)
        .into_iter()
        .map(|text| {
            let same = |p: &Line| {
                let values = p.values(text);
                values.is_some_and(|v| !v.iter().any(|(_, text)| is_an_edit(text)))
            };
            let pattern = || patterns.iter().find(|(_, p)| same(p));
            plain
                .get(text)
                .copied()
                .or_else(|| pattern().map(|(source, _)| *source))
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Step {
    Both(usize),
    Repo(usize),
    Mac(usize),
}

fn steps(repo: &[&str], mac: &[Option<&str>]) -> Vec<Step> {
    let same = |i: usize, j: usize| mac[j] == Some(repo[i]);
    let most = repo.len().min(mac.len());
    let start = (0..most).take_while(|i| same(*i, *i)).count();
    let end = (0..most - start)
        .take_while(|k| same(repo.len() - 1 - k, mac.len() - 1 - k))
        .count();
    let (rows, columns) = (repo.len() - start - end, mac.len() - start - end);
    let mut out: Vec<Step> = (0..start).map(Step::Both).collect();
    let (mut i, mut j) = (0, 0);
    if rows.saturating_mul(columns) <= MOST_CELLS {
        let wide = columns + 1;
        let mut longest = vec![0u32; (rows + 1) * wide];
        for a in (0..rows).rev() {
            for b in (0..columns).rev() {
                longest[a * wide + b] = if same(start + a, start + b) {
                    longest[(a + 1) * wide + b + 1] + 1
                } else {
                    longest[(a + 1) * wide + b].max(longest[a * wide + b + 1])
                };
            }
        }
        while i < rows && j < columns {
            if same(start + i, start + j) {
                out.push(Step::Both(start + i));
                (i, j) = (i + 1, j + 1);
            } else if longest[(i + 1) * wide + j] >= longest[i * wide + j + 1] {
                out.push(Step::Repo(start + i));
                i += 1;
            } else {
                out.push(Step::Mac(start + j));
                j += 1;
            }
        }
    }
    out.extend((i..rows).map(|a| Step::Repo(start + a)));
    out.extend((j..columns).map(|b| Step::Mac(start + b)));
    out.extend((repo.len() - end..repo.len()).map(Step::Both));
    out
}

fn hidden(count: usize) -> String {
    format!(
        "+({} on this Mac that the repository does not have, not shown because a secret could be in there)",
        n(count, "line", "lines")
    )
}

fn shown(steps: &[Step], repo: &[&str], mac: &[Option<&str>]) -> Vec<String> {
    let changed: Vec<usize> = (0..steps.len())
        .filter(|i| !matches!(steps[*i], Step::Both(_)))
        .collect();
    let mut near = vec![false; steps.len()];
    for at in &changed {
        let last = (at + AROUND).min(steps.len() - 1);
        near[at.saturating_sub(AROUND)..=last].fill(true);
    }
    let bare = |text: &str| text.trim_end_matches(LINE_ENDS).to_string();
    let mut out = Vec::new();
    let mut unseen = 0;
    for (i, step) in steps.iter().enumerate() {
        let line = match step {
            Step::Mac(j) if mac[*j].is_none() => {
                unseen += 1;
                continue;
            }
            _ if !near[i] => continue,
            Step::Mac(j) => format!("+{}", bare(mac[*j].unwrap_or_default())),
            Step::Repo(j) => format!("-{}", bare(repo[*j])),
            Step::Both(j) if i == 0 || near[i - 1] => format!(" {}", bare(repo[*j])),
            Step::Both(j) => {
                if unseen > 0 {
                    out.push(hidden(std::mem::take(&mut unseen)));
                }
                out.push(format!("@@ line {} @@", j + 1));
                format!(" {}", bare(repo[*j]))
            }
        };
        if unseen > 0 {
            out.push(hidden(std::mem::take(&mut unseen)));
        }
        out.push(line);
    }
    if unseen > 0 {
        out.push(hidden(unseen));
    }
    out
}

pub fn differences(copy: &[u8], mac: &[u8]) -> Difference {
    if copy.len() > LARGEST_COPY || mac.len() > LARGEST_COPY {
        return Difference::TooLarge;
    }
    let (copy, mac) = (String::from_utf8_lossy(copy), String::from_utf8_lossy(mac));
    let repo = lines(&copy);
    let known = known_lines(&repo, &mac);
    let steps = steps(&repo, &known);
    if steps.iter().all(|s| matches!(s, Step::Both(_))) {
        return Difference::Same;
    }
    Difference::Lines(shown(&steps, &repo, &known))
}
