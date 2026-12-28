use crate::ctx::Ctx;
use crate::machines::folders::below_the_top;
use crate::repo;
use crate::system::Output;
use crate::unicode::composed;
use anyhow::Result;
use std::collections::{BTreeMap, HashMap};
use std::os::unix::ffi::OsStrExt;

const AT_ONCE: usize = 200;
const NO_SUCH_COMMIT: i32 = 1;
const LINK: &str = "120000";

struct Entry {
    link: bool,
    sum: String,
    path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InGit {
    Yes,
    No,
    Unknown,
}

type Tree = BTreeMap<String, Vec<Entry>>;

pub fn folded(path: &str) -> String {
    composed(path).to_lowercase()
}

fn git(ctx: &Ctx, args: &[&str]) -> Option<Output> {
    let repo = ctx.repo.to_string_lossy();
    let mut all = vec!["-C", &repo];
    all.extend(args);
    ctx.sys.run("git", &all).ok()
}

fn parsed(listed: &str) -> Tree {
    let mut tree = Tree::new();
    for entry in listed.split('\0') {
        let Some((facts, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut facts = facts.split(' ');
        let link = facts.next() == Some(LINK);
        let sum = facts.nth(1).unwrap_or_default().to_string();
        let same_name = tree.entry(folded(path)).or_default();
        same_name.push(Entry {
            link,
            sum,
            path: path.to_string(),
        });
    }
    tree
}

fn tree(ctx: &Ctx) -> Option<Tree> {
    let listed = git(ctx, &["ls-tree", "-r", "-z", "--full-tree", "HEAD"])?;
    if listed.ok() {
        return Some(parsed(&listed.stdout_str()));
    }
    let commit = git(ctx, &["rev-parse", "--verify", "--quiet", "HEAD"])?;
    (commit.code == NO_SUCH_COMMIT).then(Tree::new)
}

fn sums(ctx: &Ctx, how: &[&str], files: &[&String]) -> Vec<String> {
    let mut args = vec!["hash-object"];
    args.extend(how);
    args.push("--");
    args.extend(files.iter().map(|f| f.as_str()));
    let out = git(ctx, &args).filter(Output::ok);
    let found: Vec<String> = out.map_or_else(Vec::new, |out| {
        out.stdout_str().lines().map(String::from).collect()
    });
    match found.len() == files.len() {
        true => found,
        false => vec![String::new(); files.len()],
    }
}

pub fn objects(ctx: &Ctx, ids: &[&str]) -> Result<HashMap<String, Vec<u8>>> {
    let dir = ctx.repo.to_string_lossy();
    let args = ["-C", &*dir, "cat-file", "--batch"];
    let asked: String = ids.iter().map(|id| format!("{id}\n")).collect();
    let out = ctx.sys.run_input("git", &args, asked.as_bytes())?;
    let mut rest = out.stdout.as_slice();
    let mut held = HashMap::new();
    while let Some(end) = rest.iter().position(|b| *b == b'\n') {
        let head = String::from_utf8_lossy(&rest[..end]).into_owned();
        rest = &rest[end + 1..];
        if head.ends_with(" missing") {
            continue;
        }
        let mut words = head.split(' ');
        let (id, size) = (words.next(), words.nth(1));
        let size: usize = size.and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
        let (Some(id), Some(data)) = (id, rest.get(..size)) else {
            break;
        };
        held.insert(id.to_string(), data.to_vec());
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    Ok(held)
}

fn unix_lines(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for (at, byte) in text.iter().enumerate() {
        if *byte != b'\r' || text.get(at + 1) != Some(&b'\n') {
            out.push(*byte);
        }
    }
    out
}

fn comes_back(ctx: &Ctx, file: &String, entries: &[Entry]) -> InGit {
    let filtered = sums(ctx, &[], &[file]).remove(0);
    let entry = entries.iter().find(|e| !e.link && e.sum == filtered);
    let Some(entry) = entry else {
        return match filtered.is_empty() {
            true => InGit::Unknown,
            false => InGit::No,
        };
    };
    let spec = format!("HEAD:{}", entry.path);
    let back = git(ctx, &["cat-file", "--filters", &spec]).filter(Output::ok);
    let here = ctx.sys.read(&ctx.repo.join(file)).ok().flatten();
    let (Some(back), Some(here)) = (back, here) else {
        return InGit::Unknown;
    };
    let same = match here.contains(&0) {
        true => back.stdout == here,
        false => unix_lines(&back.stdout) == unix_lines(&here),
    };
    match same {
        true => InGit::Yes,
        false => InGit::No,
    }
}

fn link(ctx: &Ctx, file: &str, entries: &[Entry]) -> InGit {
    let Some(entry) = entries.iter().find(|e| e.link) else {
        return InGit::No;
    };
    let then = git(ctx, &["cat-file", "blob", &entry.sum]).filter(Output::ok);
    let now = ctx.sys.read_link(&ctx.repo.join(file));
    let (Some(then), Some(now)) = (then, now) else {
        return InGit::Unknown;
    };
    match then.stdout == now.as_os_str().as_bytes() {
        true => InGit::Yes,
        false => InGit::No,
    }
}

pub fn keeps(ctx: &Ctx, prefix: &str, files: &[String]) -> BTreeMap<String, InGit> {
    let mut kept: BTreeMap<String, InGit> = BTreeMap::new();
    let Some(tree) = tree(ctx) else {
        return files.iter().map(|f| (f.clone(), InGit::Unknown)).collect();
    };
    let mut plain: Vec<(&String, &Vec<Entry>)> = Vec::new();
    for file in files {
        let path = ctx.repo.join(file);
        let known = match tree.get(&folded(&format!("{prefix}{file}"))) {
            None => InGit::No,
            Some(entries) if ctx.sys.is_symlink(&path) => link(ctx, file, entries),
            Some(entries) if ctx.sys.read(&path).is_ok() => {
                plain.push((file, entries));
                continue;
            }
            Some(_) => InGit::Unknown,
        };
        kept.insert(file.clone(), known);
    }
    for some in plain.chunks(AT_ONCE) {
        let names: Vec<&String> = some.iter().map(|(file, _)| *file).collect();
        let sums = sums(ctx, &["--no-filters"], &names);
        let same = |entries: &[Entry], sum: &String| {
            let mut plain = entries.iter().filter(|e| !e.link);
            plain.any(|e| e.sum == *sum)
        };
        let all = some.iter().zip(&sums);
        let found = all.filter(|((_, entries), sum)| same(entries, sum));
        let found: Vec<&str> = found.map(|(_, sum)| sum.as_str()).collect();
        let readable = objects(ctx, &found).unwrap_or_default();
        for ((file, entries), sum) in some.iter().zip(&sums) {
            let known = match same(entries, sum) {
                true if readable.contains_key(sum) => InGit::Yes,
                true => InGit::Unknown,
                false => comes_back(ctx, file, entries),
            };
            kept.insert(file.to_string(), known);
        }
    }
    kept
}

pub fn has_none(ctx: &Ctx, files: &[&str]) -> Option<bool> {
    let tree = tree(ctx)?;
    let prefix = below_the_top(ctx).unwrap_or_default();
    let known = |file: &&str| tree.contains_key(&folded(&format!("{prefix}{file}")));
    Some(!files.iter().any(known))
}

pub fn holds(ctx: &Ctx, rel: &str, same: &dyn Fn(&[u8]) -> bool) -> bool {
    if !repo::is_git(ctx.sys, &ctx.repo) {
        return false;
    }
    let tree = tree(ctx).unwrap_or_default();
    let end = format!("/{}", folded(rel));
    let named = tree.iter().filter(|(path, _)| path.ends_with(&end));
    let mut files = named.flat_map(|(_, all)| all).filter(|e| !e.link);
    files.any(|e| {
        let then = git(ctx, &["cat-file", "blob", &e.sum]).filter(Output::ok);
        then.is_some_and(|then| same(&then.stdout))
    })
}
