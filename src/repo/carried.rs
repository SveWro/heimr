use super::*;
use crate::machines::folders::{moved_entries, places_in};
use crate::machines::rename::rename_in;
use crate::machines::renames::{at, in_order, section, Renamed};
use crate::names::Group;
use since::{chains, Chain, Doubt, Seen, Since};

pub(super) struct Carried {
    pub base: String,
    pub onto: String,
    pub tip: String,
    told: String,
    folders: String,
}

struct Side<'a> {
    rev: &'a str,
    by: String,
    by_hand: &'a str,
    steps: Vec<Renamed>,
    ahead: Vec<Renamed>,
}

fn lists<'t>(doc: &'t toml::Table, profile: &str) -> Vec<(&'t String, &'t toml::Value)> {
    let machines = doc.get("machine").and_then(toml::Value::as_table);
    let lists = machines.into_iter().flatten();
    let lists = lists.filter_map(|(name, machine)| Some((name, machine.get("profiles")?)));
    let uses = |list: &toml::Value| {
        let mut names = list.as_array().into_iter().flatten();
        names.any(|name| name.as_str() == Some(profile))
    };
    lists.filter(|(_, list)| uses(list)).collect()
}

fn changes(ctx: &Ctx, [base, rev]: [&str; 2], step: &Renamed) -> Result<bool> {
    let (group, names) = (step.group, [&step.from, &step.to]);
    let (Some(was), Some(is)) = (table_at(ctx, base), table_at(ctx, rev)) else {
        return Ok(false);
    };
    let same_lists = group == Group::Machine || {
        let before = lists(&was, &step.from);
        lists(&is, &step.from)
            .iter()
            .all(|list| before.contains(list))
    };
    let differs = |name: &&String| section(&was, group, name) != section(&is, group, name);
    if names.iter().any(differs) || !same_lists {
        return Ok(true);
    }
    let Some(config) = coming_config(ctx, rev) else {
        return Ok(false);
    };
    let places = names.map(|name| places_in(&config, &group.layer(name)));
    let places = places.iter().flatten();
    let places: Vec<String> = places.map(|p| format!(":(literal){p}")).collect();
    let mut args = vec!["--no-renames", base, rev, "--"];
    args.extend(places.iter().map(String::as_str));
    Ok(!differing(ctx, &args)?.is_empty())
}

fn new_at(ctx: &Ctx, rev: &str, was: &[Renamed]) -> Vec<Renamed> {
    let mut steps = at(ctx, rev);
    steps.retain(|step| !was.contains(step));
    steps
}

pub(super) fn waits_for_commit(ctx: &Ctx, upstream: &str) -> Option<String> {
    let coming = new_at(ctx, upstream, &at(ctx, "HEAD"));
    chains(&coming).into_iter().find_map(|(group, old, end)| {
        let places = places_in(&ctx.config, &group.layer(old));
        let files = a_commit_would_ask_about(ctx, &places);
        if files.is_empty() {
            return None;
        }
        let first = coming.iter().find(|s| s.group == group && s.from == old)?;
        let new = match end == old {
            true if matches!(doubt(ctx, ["HEAD", upstream], &coming), Ok(None)) => return None,
            true => &first.to,
            false => end,
        };
        Some(format!(
            "{} was renamed to {} there, and uncommitted changes are in {}",
            group.header(old),
            group.header(new),
            crate::agent::listing(&files)
        ))
    })
}

const BY_THIS_MAC: &str = "by this Mac's commits";
const AS_IT_WAS: &str = "so heimr left everything unchanged, including the local commits";

fn git_here(ctx: &Ctx) -> String {
    let repo = crate::output::shell_quote(&ctx.repo.to_string_lossy());
    format!("git -C {repo}")
}

fn by_hand(ctx: &Ctx, [base, orig, upstream]: [&str; 3]) -> String {
    let git = git_here(ctx);
    let short = |rev: &str| rev.chars().take(10).collect::<String>();
    let kept = format!("heimr-kept-{}", short(orig));
    format!(
        "To combine by hand, run these one after the other: `{git} branch {kept}` keeps the local commits, `{git} reset --keep {upstream}` takes the other side, and `{git} diff {} {kept}` shows what the local commits changed.\nPut that in under the right name, and `heimr commit --push` publishes it.",
        short(base)
    )
}

fn in_the_way(side: &Side, what: &str, step: &Renamed) -> anyhow::Error {
    let (old, new) = (step.group.header(&step.from), step.group.header(&step.to));
    anyhow::anyhow!(
        "{old} was renamed to {new} {}, and {what} on the other side already, {AS_IT_WAS}\n{}",
        side.by,
        side.by_hand
    )
}

struct Index<'a> {
    ctx: &'a Ctx<'a>,
    path: String,
}

impl Index<'_> {
    fn git(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let repo = self.ctx.repo.to_string_lossy();
        let all = [&["-C", &repo], args].concat();
        let env = [("GIT_INDEX_FILE", self.path.as_str())];
        done(self.ctx.sys.run_input_env("git", &all, input, &env)?, args)
    }

    fn listed(&self, folder: &str) -> Result<String> {
        let spec = format!(":(literal){folder}");
        let args = ["ls-files", "--stage", "--full-name", "-z", "--", &spec];
        self.git(&args, b"")
    }

    fn put(&self, lines: &str) -> Result<()> {
        let args = ["update-index", "-z", "--index-info"];
        self.git(&args, lines.as_bytes()).map(|_| ())
    }

    fn rename(&self, side: &Side, config: &Config, step: &Renamed) -> Result<()> {
        let top = prefix(self.ctx);
        let [old, new] =
            [&step.from, &step.to].map(|name| places_in(config, &step.group.layer(name)));
        for (from, to) in old.iter().zip(&new).filter(|(from, to)| from != to) {
            let entries = self.listed(from)?;
            if entries.is_empty() {
                continue;
            }
            if !self.listed(to)?.is_empty() {
                let what = format!("files are in {to}");
                return Err(in_the_way(side, &what, step));
            }
            let skip = format!("{top}{from}").split('/').count();
            self.put(&moved_entries(&entries, skip, &format!("{top}{to}")))?;
        }
        Ok(())
    }

    fn tree(&self, rev: &str, side: &Side) -> Result<String> {
        let ctx = self.ctx;
        self.git(&["read-tree", rev], b"")?;
        let mut text = config_at(ctx, rev).context("heimr.toml could not be read")?;
        for step in &side.steps {
            let config = config_in(ctx, rev, &text)?;
            let made_too = side.ahead.iter().any(|own| own.same_names(step));
            if made_too || !step.group.has(&config, &step.from) {
                continue;
            }
            if step.group.has(&config, &step.to) {
                let what = format!("{} is there", step.group.header(&step.to));
                return Err(in_the_way(side, &what, step));
            }
            self.rename(side, &config, step)?;
            let mut doc: DocumentMut = text.parse()?;
            rename_in(&mut doc, step.group, (&step.from, &step.to));
            text = doc.to_string();
        }
        let blob = self.git(&["hash-object", "-w", "--stdin"], text.as_bytes())?;
        let place = format!("{}{CONFIG_FILE}", prefix(ctx));
        self.put(&format!("100644 {blob} 0\t{place}\0"))?;
        self.git(&["write-tree"], b"")
    }
}

pub(super) fn done(out: Output, args: &[&str]) -> Result<String> {
    if !out.ok() {
        bail!(
            "git {} failed: {}; nothing was changed",
            args[0],
            said(&out)
        );
    }
    Ok(out.stdout_str().trim().to_string())
}

fn commit_of(ctx: &Ctx, tree: &str, parent: Option<&str>, message: &str) -> Result<String> {
    let mut args = vec!["commit-tree", "--no-gpg-sign", "-m", message];
    args.extend(parent.iter().flat_map(|parent| ["-p", parent]));
    args.push(tree);
    done(git(ctx, &args)?, &args)
}

fn own_message(ctx: &Ctx, base: &str, tip: &str) -> Result<String> {
    let range = format!("{base}..{tip}");
    let log = |format: &str| {
        let args = ["log", "--no-show-signature", "--reverse", format, &range];
        git(ctx, &args)
    };
    let subjects = lines(&log("--format=%s")?);
    Ok(match subjects.len() {
        1 => log("--format=%B")?.stdout_str().trim_end().to_string(),
        _ => format!("heimr: combined {}", subjects.join("; ")),
    })
}

fn came_from(steps: &[Renamed]) -> Vec<Chain<'_>> {
    let mut found = chains(steps);
    found.retain(|(_, old, new)| old != new);
    found
}

fn told(side: &Side) -> Vec<String> {
    let all = came_from(&side.steps).into_iter();
    let all = all.map(|(group, old, new)| {
        let (old, new) = (group.header(old), group.header(new));
        format!("{old} was renamed to {new} {}", side.by)
    });
    all.collect()
}

fn folders(ctx: &Ctx, side: &Side) -> Vec<String> {
    let all = came_from(&side.steps).into_iter();
    let all = all.filter_map(|(group, old, new)| {
        let first = |name| {
            places_in(&ctx.config, &group.layer(name))
                .into_iter()
                .next()
        };
        Some(format!(
            "{} is {} on the other side",
            first(new)?,
            first(old)?
        ))
    });
    all.collect()
}

fn build(ctx: &Ctx, base: &str, (here, there): (&Side, &Side)) -> Result<Carried> {
    let name = format!("heimr-index-{}", std::process::id());
    let path = ctx.sys.temp_dir().join(name);
    let index = Index {
        ctx,
        path: path.to_string_lossy().into_owned(),
    };
    let both = Side {
        rev: base,
        by: here.by.clone(),
        by_hand: here.by_hand,
        steps: in_order([here.steps.clone(), here.ahead.clone()].concat()),
        ahead: Vec::new(),
    };
    let built = (|| {
        let base_tree = index.tree(base, &both)?;
        let made = commit_of(ctx, &base_tree, None, "heimr: base")?;
        let tip = index.tree(here.rev, here)?;
        let message = own_message(ctx, base, here.rev)?;
        let onto = match there.steps.is_empty() {
            true => there.rev.to_string(),
            false => {
                let tree = index.tree(there.rev, there)?;
                commit_of(ctx, &tree, Some(&made), "heimr: upstream")?
            }
        };
        Ok(Carried {
            tip: commit_of(ctx, &tip, Some(&made), &message)?,
            base: made,
            onto,
            told: [told(here), told(there)].concat().join("\n"),
            folders: [folders(ctx, here), folders(ctx, there)]
                .concat()
                .join("\n"),
        })
    })();
    let _ = ctx.sys.remove(&path);
    built
}

fn changes_what_it_renames(ctx: &Ctx, [base, rev]: [&str; 2], step: &Renamed) -> bool {
    let (Some(was), Some(is)) = (table_at(ctx, base), table_at(ctx, rev)) else {
        return false;
    };
    let before = section(&was, step.group, &step.from);
    before.is_some() && before != section(&is, step.group, &step.to)
}

fn doubt(ctx: &Ctx, range: [&str; 2], steps: &[Renamed]) -> Result<Option<Doubt>> {
    if steps.is_empty() {
        return Ok(None);
    }
    Ok(Since::read(ctx, range)?.doubts(steps).into_iter().next())
}

fn renames_twice(here: &[Renamed], there: &[Renamed]) -> Option<Renamed> {
    let differs = |own: &Renamed, step: &Renamed| own.shares_a_name(step) && !own.same_names(step);
    let mut there = there.iter();
    let twice = there.find(|step| here.iter().any(|own| differs(own, step)));
    twice.cloned()
}

fn another_there(ctx: &Ctx, base: &str, side: &Side) -> Option<anyhow::Error> {
    let (was, is) = (table_at(ctx, base)?, table_at(ctx, side.rev)?);
    let is_new = |step: &&Renamed| {
        let [before, now] = [&was, &is].map(|doc| section(doc, step.group, &step.from));
        before.is_none() && now.is_some()
    };
    let step = side.steps.iter().find(is_new)?;
    let what = format!("another {} is there", step.group.header(&step.from));
    Some(in_the_way(side, &what, step))
}

fn files_of(ctx: &Ctx, rev: &str, layer: &crate::tomlutil::Layer) -> Option<Vec<String>> {
    let places = places_in(&coming_config(ctx, rev)?, layer);
    let id = |place: &String| {
        let there = format!("{rev}:./{place}");
        let out = git(ctx, &["rev-parse", "--verify", "--quiet", &there]);
        out.ok().map(|out| out.stdout_str().trim().to_string())
    };
    places.iter().map(id).collect()
}

fn taken_there(ctx: &Ctx, base: &str, side: &Side) -> Option<anyhow::Error> {
    let (was, is) = (table_at(ctx, base)?, table_at(ctx, side.rev)?);
    let is_taken = |(group, old, new): &Chain| {
        let [before, gone] = [&was, &is].map(|doc| section(doc, *group, old));
        let [free, taken] = [&was, &is].map(|doc| section(doc, *group, new));
        let went = before.is_some() && gone.is_none();
        let files = |rev, name| files_of(ctx, rev, &group.layer(name));
        let is_same = || taken == before && files(base, old) == files(side.rev, new);
        went && free.is_none() && taken.is_some() && !is_same()
    };
    let (group, old, new) = came_from(&side.steps).into_iter().find(is_taken)?;
    let mut steps = side.steps.iter();
    let last = steps.rfind(|step| step.group == group && step.to == new)?;
    if side.ahead.iter().any(|own| own.same_names(last)) {
        return None;
    }
    let step = Renamed {
        from: old.to_string(),
        ..last.clone()
    };
    let what = format!("{} is there", group.header(new));
    Some(in_the_way(side, &what, &step))
}

pub(super) fn needed(ctx: &Ctx, revs: [&str; 3], prefer: Prefer) -> Result<Option<Carried>> {
    let [base, orig, upstream] = revs;
    if base.is_empty() {
        return Ok(None);
    }
    let was = at(ctx, base);
    let (mut here, mut there) = (new_at(ctx, orig, &was), new_at(ctx, upstream, &was));
    let any_changes = |rev: &str, steps: &[Renamed]| -> Result<bool> {
        let mut found = steps.iter().map(|step| changes(ctx, [base, rev], step));
        found.try_fold(false, |any, one| Ok(any || one?))
    };
    let own_may_lose = |step| changes_what_it_renames(ctx, [base, orig], step);
    let prefers = prefer != Prefer::Neither && here.iter().any(own_may_lose);
    if !prefers && !any_changes(orig, &there)? && !any_changes(upstream, &here)? {
        return Ok(None);
    }
    let way = by_hand(ctx, revs);
    let on_upstream = format!("on {upstream}");
    for (steps, by, [rev, other]) in [
        (&mut there, on_upstream.as_str(), [upstream, orig]),
        (&mut here, BY_THIS_MAC, [orig, upstream]),
    ] {
        let Some(doubt) = doubt(ctx, [base, rev], steps)? else {
            continue;
        };
        if any_changes(other, steps)? {
            bail!(
                "{}, so heimr cannot determine where the changes on the other side belong and left everything unchanged, including the local commits\n{way}",
                since::told(&doubt, by)
            );
        }
        if rev != orig || !prefers {
            steps.clear();
        }
    }
    let common: Vec<Renamed> = here.iter().filter(|r| there.contains(r)).cloned().collect();
    here.retain(|r| !common.contains(r));
    there.retain(|r| !common.contains(r));
    let side = |rev, by: &str, steps: &[Renamed], ahead: &[Renamed]| Side {
        rev,
        by: by.to_string(),
        by_hand: &way,
        steps: steps.to_vec(),
        ahead: [ahead, &common[..]].concat(),
    };
    let ours = side(orig, &on_upstream, &there, &here);
    let theirs = side(upstream, BY_THIS_MAC, &here, &there);
    if let Some(step) = renames_twice(&here, &there) {
        return Err(in_the_way(&ours, "one of the names was renamed", &step));
    }
    for side in [&ours, &theirs] {
        let taken = || taken_there(ctx, base, side);
        if let Some(e) = another_there(ctx, base, side).or_else(taken) {
            return Err(e);
        }
    }
    match here.is_empty() && there.is_empty() && common.is_empty() {
        true => Ok(None),
        false => build(ctx, base, (&ours, &theirs)).map(Some),
    }
}

pub(super) fn refuse_to_join(ctx: &Ctx, revs: [&str; 3], moves: bool) -> Result<()> {
    let [base, orig, upstream] = revs;
    let here = new_at(ctx, orig, &at(ctx, base));
    if here.is_empty() {
        return Ok(());
    }
    let mut doubts = Since::read(ctx, [base, orig])?.doubts(&here).into_iter();
    let Some(one) = doubts.find(|(_, seen)| !matches!(seen, Seen::More)) else {
        return Ok(());
    };
    let way = match moves {
        true => by_hand(ctx, revs),
        false => format!(
            "`{git} merge --no-edit {upstream}` keeps the local commits as they are; if it ends in a conflict, edit what Git marked and run `{git} add --update` first, and `heimr commit --push` publishes them",
            git = git_here(ctx)
        ),
    };
    bail!(
        "{}. Combining with {upstream} would make one commit of both, and no other Mac could distinguish them then, {AS_IT_WAS}\n{way}",
        since::told(&one, BY_THIS_MAC)
    )
}

impl Carried {
    pub fn explained(&self, e: &anyhow::Error) -> anyhow::Error {
        anyhow::anyhow!(
            "{}",
            format!("{e:#}\n{}\n{}", self.told, self.folders).trim()
        )
    }

    pub fn tell(&self) {
        if !self.told.is_empty() {
            ui::note(&format!(
                "{}; heimr moved what the other side had changed under the old name",
                self.told.replace('\n', ", ")
            ));
        }
    }
}
