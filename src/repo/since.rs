use super::carried::done;
use super::*;
use crate::machines::folders::places_in;
use crate::machines::rename::rename_in;
use crate::machines::renames::{end_of, in_tree, section, Renamed};
use crate::names::Group;

#[derive(Clone, Copy)]
pub(super) enum Seen {
    Again,
    Gone,
    More,
}

pub(super) type Doubt = (Renamed, Seen);

pub(super) struct Since<'a> {
    ctx: &'a Ctx<'a>,
    commits: Vec<(String, Vec<String>)>,
    held: HashMap<String, [String; 2]>,
    tables: HashMap<String, toml::Table>,
    notes: HashMap<String, Vec<Renamed>>,
}

pub(super) type Chain<'r> = (Group, &'r str, &'r str);

pub(super) fn chains(steps: &[Renamed]) -> Vec<Chain<'_>> {
    let mut found: Vec<Chain> = Vec::new();
    for step in steps {
        if found.contains(&(step.group, &step.from, &step.to)) {
            continue;
        }
        let earlier =
            |(group, _, now): &&mut Chain| (*group, *now) == (step.group, step.from.as_str());
        match found.iter_mut().find(earlier) {
            Some(known) => known.2 = &step.to,
            None => found.push((step.group, &step.from, &step.to)),
        }
    }
    found
}

fn goes_to_another(all: &[Renamed], place: usize) -> bool {
    let mut last = &all[place];
    for next in &all[place + 1..] {
        if next.group == last.group && next.to == last.to && !next.same_names(last) {
            return true;
        }
        if next.group == last.group && next.from == last.to {
            last = next;
        }
    }
    false
}

fn objects(ctx: &Ctx, commits: &[&String]) -> Result<HashMap<String, [String; 2]>> {
    let dir = ctx.repo.to_string_lossy();
    let args = ["-C", &dir, "cat-file", "--batch-check=%(objectname)"];
    let asked = commits.iter();
    let asked: String = asked
        .map(|c| format!("{c}:./{CONFIG_FILE}\n{c}:./{}\n", renames::DIR))
        .collect();
    let told = done(
        ctx.sys.run_input("git", &args, asked.as_bytes())?,
        &args[2..],
    )?;
    let ids: Vec<&str> = told.lines().collect();
    let pairs = ids.as_chunks::<2>().0.iter();
    let pairs = pairs.map(|pair| pair.map(String::from));
    Ok(commits.iter().map(|c| (*c).clone()).zip(pairs).collect())
}

impl<'a> Since<'a> {
    pub fn read(ctx: &'a Ctx<'a>, [base, rev]: [&str; 2]) -> Result<Since<'a>> {
        let args = ["rev-list", "--parents", rev, &format!("^{base}")];
        let listed = done(git(ctx, &args)?, &args)?;
        let mut commits = Vec::new();
        for line in listed.lines() {
            let mut ids = line.split(' ').map(String::from);
            commits.extend(ids.next().map(|commit| (commit, ids.collect::<Vec<_>>())));
        }
        let all = commits
            .iter()
            .flat_map(|(c, parents)| parents.iter().chain([c]));
        let all: HashSet<&String> = all.collect();
        let held = objects(ctx, &all.into_iter().collect::<Vec<_>>())?;
        let is_id = |id: &&str| id.chars().all(|c| c.is_ascii_hexdigit());
        let ids = |at: usize| {
            held.values()
                .map(move |pair| pair[at].as_str())
                .filter(is_id)
        };
        let configs: HashSet<&str> = ids(0).collect();
        let configs: Vec<&str> = configs.into_iter().collect();
        let texts = crate::commands::contents(ctx, &configs)?.into_iter();
        let table = |bytes| config_text(bytes).ok()?.parse().ok();
        let folders: HashSet<&str> = ids(1).collect();
        let folders = folders.into_iter();
        Ok(Since {
            ctx,
            tables: texts
                .filter_map(|(id, text)| Some((id, table(text)?)))
                .collect(),
            notes: folders
                .map(|id| (id.to_string(), in_tree(ctx, id)))
                .collect(),
            commits,
            held,
        })
    }

    fn notes(&self, commit: &str) -> &[Renamed] {
        let notes = self
            .held
            .get(commit)
            .and_then(|held| self.notes.get(&held[1]));
        notes.map(Vec::as_slice).unwrap_or_default()
    }

    fn section(&self, commit: &str, group: Group, name: &str) -> Option<&toml::Value> {
        section(self.tables.get(&self.held.get(commit)?[0])?, group, name)
    }

    fn files(&self, commit: &str, group: Group, name: &str) -> Option<Vec<String>> {
        let config = coming_config(self.ctx, commit)?;
        let places = places_in(&config, &group.layer(name)).into_iter();
        let listed = places.map(|place| {
            let at = format!("{commit}:./{place}");
            let out = git(self.ctx, &["ls-tree", "-r", "-z", &at]);
            let out = out.ok().filter(Output::ok);
            out.map(|out| out.stdout_str().to_string())
                .unwrap_or_default()
        });
        Some(listed.collect())
    }

    fn only_renames(&self, commit: &str, parent: &str, steps: &[Renamed]) -> Option<bool> {
        let mut chains = chains(steps);
        for (group, old, new) in &mut chains {
            let was_made =
                |n: &Renamed| (n.group, n.from.as_str(), n.to.as_str()) == (*group, *old, *new);
            let is_gone = self.section(parent, *group, old).is_none();
            if is_gone && self.notes(parent).iter().any(was_made) {
                *old = new;
            }
        }
        let mut doc: DocumentMut = config_at(self.ctx, parent)?.parse().ok()?;
        for (group, old, new) in chains.iter().filter(|(_, old, new)| old != new) {
            rename_in(&mut doc, *group, (old, new));
        }
        let renamed: toml::Table = doc.to_string().parse().ok()?;
        Some(chains.into_iter().all(|(group, old, new)| {
            let is = self.section(commit, group, new);
            let was_free = old == new || self.section(parent, group, new).is_none();
            let same = is.is_some() && is == section(&renamed, group, new);
            same && was_free && self.files(commit, group, new) == self.files(parent, group, old)
        }))
    }

    fn speaks_against(&self, step: &Renamed) -> Option<Seen> {
        for (commit, parents) in &self.commits {
            let notes = self.notes(commit);
            let Some(place) = notes.iter().position(|note| note == step) else {
                continue;
            };
            let end = end_of(notes, place);
            let is_there = |name: &str| self.section(commit, step.group, name).is_some();
            if end != step.from && is_there(&step.from) {
                return Some(Seen::Again);
            }
            if !is_there(&end) || goes_to_another(notes, place) {
                return Some(Seen::Gone);
            }
            let mut came = notes.to_vec();
            came.retain(|note| !parents.iter().any(|p| self.notes(p).contains(note)));
            let parent = parents.first();
            let only = || self.only_renames(commit, parent?, &came);
            if came.contains(step) && only() != Some(true) {
                return Some(Seen::More);
            }
        }
        None
    }

    pub fn doubts(&self, steps: &[Renamed]) -> Vec<Doubt> {
        let against = |step: &Renamed| Some((step.clone(), self.speaks_against(step)?));
        steps.iter().filter_map(against).collect()
    }
}

pub(super) fn told((step, seen): &Doubt, by: &str) -> String {
    let [old, new] = [&step.from, &step.to].map(|name| step.group.header(name));
    let what = match seen {
        Seen::Again => format!(", and there was a {old} again since"),
        Seen::Gone => format!(", and {new} was taken out since"),
        Seen::More => " in a commit that changed more than the name".to_string(),
    };
    format!("{old} was renamed to {new} {by}{what}")
}
