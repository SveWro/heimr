use super::*;
use crate::areas::packages::PackageKind;

pub(super) struct Rule {
    pub path: String,
    pub rule: String,
    pub file: String,
}

pub(super) fn from_managed(ctx: &Ctx, prefix: &str, managed: &[String], source: &str) -> bool {
    let within = source.strip_prefix(prefix).unwrap_or_default();
    (within.ends_with("/.gitignore") && managed.iter().any(|m| below(within, m)))
        || is_copied(ctx, managed, Path::new(source))
}

fn is_copied(ctx: &Ctx, managed: &[String], source: &Path) -> bool {
    if !source.is_absolute() {
        return false;
    }
    let real = ctx.sys.resolve(source);
    let mut folders = managed.iter().map(|m| ctx.repo.join(m));
    if folders.any(|folder| real.starts_with(ctx.sys.resolve(&folder))) {
        return true;
    }
    let home = ctx.sys.resolve(&ctx.home);
    let places = [(source, &ctx.home), (&*real, &home)];
    places.iter().any(|(file, home)| {
        let rel = file.strip_prefix(home).ok().and_then(Path::to_str);
        rel.is_some_and(|rel| copies::deciding(ctx, rel).is_some())
    })
}

pub(super) fn hiding(ctx: &Ctx, managed: &[String], paths: &[String]) -> Result<Vec<Rule>> {
    let asked: Vec<&str> = paths.iter().map(String::as_str).collect();
    let ask = ["check-ignore", "--no-index", "-v", "-z", "--stdin"];
    let (prefix, top) = (prefix(ctx), top_folder(ctx));
    let mut found = listed(&fed(ctx, &ask, &asked)?, "", &top);
    let from_copy = |rule: &&Rule| from_managed(ctx, &prefix, managed, &rule.file);
    let doubted: Vec<&str> = found.iter().filter(from_copy).map(|r| &*r.path).collect();
    let beside = beside_managed(ctx, managed, &doubted)?;
    let is_folder = |path: &str| ctx.sys.is_dir(&ctx.repo.join(path));
    let overridden = |rule: &Rule| from_copy(&rule) && is_folder(&rule.path);
    found.retain(|rule| !overridden(rule) && beside.iter().all(|b| b.path != rule.path));
    found.extend(beside);
    Ok(found)
}

pub(super) fn single_places(ctx: &Ctx, paths: &[String]) -> Result<Vec<String>> {
    let is_folder = |rel: &String| ctx.sys.is_dir(&ctx.repo.join(rel));
    let mut places = paths.to_vec();
    places.retain(|rel| !is_folder(rel));
    if let Some((tap, _)) = &ctx.tap {
        let listed = |token: &str| {
            let name = format!("{tap}/{token}");
            let layers = ctx.config.layers_with_package(PackageKind::Cask, &name);
            !layers.is_empty()
        };
        let casks = crate::casks::own_casks(ctx)?.into_iter();
        let casks = casks.filter(|(token, _)| listed(token));
        let folder = crate::casks::DIR;
        let is_link = ctx.sys.is_symlink(&ctx.repo.join(folder));
        places.extend(casks.map(|(_, cask)| match is_link {
            true => folder.to_string(),
            false => format!("{folder}/{}", cask.file),
        }));
    }
    places.extend(other_spellings(ctx, &places));
    Ok(places)
}

fn parents(place: &str) -> impl Iterator<Item = &str> {
    place.match_indices('/').map(|(end, _)| &place[..end])
}

fn holds_files(ctx: &Ctx, place: &str) -> bool {
    let at = ctx.repo.join(place);
    if !ctx.sys.is_dir(&at) {
        return ctx.sys.exists(&at);
    }
    let files = ctx.sys.list_files(&at);
    files.map_or(true, |files| !files.is_empty())
}

fn as_git_names<'a>(ctx: &Ctx, names: &'a [String], rel: &str) -> Option<&'a String> {
    let same = |name: &&String| spelling(name) == spelling(rel) && same_place(ctx, name, rel);
    let exact = names.iter().find(|name| *name == rel);
    exact.or_else(|| names.iter().find(same))
}

fn all_above(places: &[String]) -> Vec<String> {
    let mut above: Vec<String> = Vec::new();
    for parent in places.iter().flat_map(|place| parents(place)) {
        if !above.iter().any(|known| known == parent) {
            above.push(parent.to_string());
        }
    }
    above
}

fn in_any_case(folders: &[String]) -> Vec<String> {
    let any_case = |rel: &String| format!(":(icase,literal){rel}");
    folders.iter().map(any_case).collect()
}

fn links_at(ctx: &Ctx, folders: &[String]) -> Result<Vec<String>> {
    if folders.is_empty() {
        return Ok(Vec::new());
    }
    let staged = matching(ctx, "--stage", &in_any_case(folders))?.into_iter();
    let links = staged.filter(|entry| entry.starts_with("160000 "));
    let links = links.filter_map(|entry| Some(entry.split_once('\t')?.1.to_string()));
    Ok(links.collect())
}

fn link_above(ctx: &Ctx, links: &[String], path: &str) -> Option<String> {
    parents(path).find_map(|parent| as_git_names(ctx, links, parent).cloned())
}

pub(super) fn as_links(ctx: &Ctx, paths: &[String]) -> Result<Vec<String>> {
    let plain: Vec<String> = paths.iter().map(|p| crate::areas::norm_rel(p)).collect();
    let links = links_at(ctx, &all_above(&plain))?;
    let mut named: Vec<String> = Vec::new();
    for (path, plain) in paths.iter().zip(&plain) {
        let link = link_above(ctx, &links, plain);
        let name = link.unwrap_or_else(|| path.clone());
        if !named.contains(&name) {
            named.push(name);
        }
    }
    Ok(named)
}

pub(super) fn beside_links(ctx: &Ctx, mut paths: Vec<String>) -> Result<Vec<String>> {
    let links = links_at(ctx, &all_above(&paths))?;
    paths.retain(|path| link_above(ctx, &links, path).is_none());
    Ok(paths)
}

pub(super) fn whole_for_git(ctx: &Ctx, places: &[String]) -> Result<Vec<String>> {
    let places: Vec<String> = places.iter().map(|p| crate::areas::norm_rel(p)).collect();
    let mut above = all_above(&places);
    let mut whole = links_at(ctx, &above)?;
    above.retain(|rel| {
        let at = ctx.repo.join(rel);
        !ctx.sys.is_symlink(&at) && ctx.sys.exists(&at.join(".git"))
    });
    if !above.is_empty() {
        let others = matching(ctx, "--others", &in_any_case(&above))?.into_iter();
        whole.extend(others.filter_map(|name| Some(name.strip_suffix('/')?.to_string())));
    }
    let mut seen: Vec<String> = Vec::new();
    for place in places {
        let parent = link_above(ctx, &whole, &place);
        let parent = parent.filter(|_| holds_files(ctx, &place));
        let named = parent.unwrap_or(place);
        if !seen.contains(&named) {
            seen.push(named);
        }
    }
    Ok(seen)
}

pub(super) struct LeftThere {
    pub module: String,
    pub files: Vec<String>,
    pub has_git: bool,
}

pub(super) fn changed_in_submodules(
    ctx: &Ctx,
    paths: &[String],
    folders: &[String],
) -> Result<Vec<LeftThere>> {
    let modules = named_submodules(ctx)?;
    if modules.is_empty() {
        return Ok(Vec::new());
    }
    let places = [&single_places(ctx, paths)?, folders].concat();
    let places: Vec<String> = places.iter().map(|p| crate::areas::norm_rel(p)).collect();
    let mut left: Vec<LeftThere> = Vec::new();
    for (name, module) in modules {
        let (within, rest) = inside(ctx, &module, &places);
        if within.is_empty() || recorded(ctx, &module)?.is_none() {
            continue;
        }
        let changed = changed_below(ctx, &module, (&rest, &ignored_changes(ctx, &name)?))?;
        left.push(LeftThere {
            has_git: changed.is_some(),
            files: changed.unwrap_or_else(|| files_in(ctx, &within)),
            module,
        });
    }
    Ok(left)
}

fn files_in(ctx: &Ctx, places: &[String]) -> Vec<String> {
    let mut files: Vec<String> = Vec::new();
    for place in places.iter().filter(|place| holds_files(ctx, place)) {
        let listed = ctx.sys.list_files(&ctx.repo.join(place));
        let listed = listed.unwrap_or_default().into_iter();
        let mut below: Vec<String> = listed
            .map(|file| file.to_string_lossy().into_owned())
            .filter(|file| !crate::ctx::in_git(file))
            .map(|file| format!("{place}/{file}"))
            .collect();
        if below.is_empty() {
            below.push(place.clone());
        }
        below.retain(|file| !files.contains(file));
        files.extend(below);
    }
    files
}

fn inside(ctx: &Ctx, module: &str, places: &[String]) -> (Vec<String>, Vec<String>) {
    let name = [module.to_string()];
    let is_module = |rel: &str| as_git_names(ctx, &name, rel).is_some();
    if places.iter().any(|p| is_module(p) || below(module, p)) {
        return (name.to_vec(), vec![".".to_string()]);
    }
    let within = places.iter().filter_map(|place| {
        let above = parents(place).find(|parent| is_module(parent))?;
        let rest = &place[above.len() + 1..];
        Some((place.clone(), format!(":(icase,literal){rest}")))
    });
    within.unzip()
}

fn recorded(ctx: &Ctx, module: &str) -> Result<Option<String>> {
    let entries = listed_in(ctx, "--stage", &[module.to_string()])?;
    let mut links = entries.iter().filter_map(|e| e.strip_prefix("160000 "));
    let commit = links.next().and_then(|link| link.split(' ').next());
    Ok(commit.map(String::from))
}

pub(super) struct Behind {
    pub module: String,
    pub recorded: String,
    pub cut_off: bool,
}

pub(super) fn behind(ctx: &Ctx) -> Result<Vec<Behind>> {
    let mut found: Vec<Behind> = Vec::new();
    for module in submodules(ctx)? {
        if !ctx.sys.exists(&ctx.repo.join(&module).join(".git")) {
            continue;
        }
        let Some(recorded) = recorded(ctx, &module)? else {
            continue;
        };
        let there = |args: &[&str]| git(ctx, &[&["-C", &*module], args].concat());
        let contains = ["merge-base", "--is-ancestor", &recorded, "HEAD"];
        if !there(&["rev-parse", "--verify", "--quiet", "HEAD"])?.ok() || there(&contains)?.ok() {
            continue;
        }
        let is_older = ["merge-base", "--is-ancestor", "HEAD", &recorded];
        let is_shallow = there(&["rev-parse", "--is-shallow-repository"])?;
        let is_shallow = is_shallow.stdout_str().trim() == "true";
        found.push(Behind {
            cut_off: is_shallow && !there(&is_older)?.ok(),
            module,
            recorded,
        });
    }
    Ok(found)
}

pub(super) fn is_recorded(ctx: &Ctx, link: &Behind) -> Result<bool> {
    Ok(recorded(ctx, &link.module)?.as_ref() == Some(&link.recorded))
}

fn ignored_changes(ctx: &Ctx, name: &str) -> Result<String> {
    let list = top_folder(ctx).join(".gitmodules");
    let list = list.to_string_lossy();
    let key = format!("submodule.{name}.ignore");
    let mut set = git(ctx, &["config", "--get", &key])?;
    if !set.ok() {
        set = git(ctx, &["config", "-f", &list, "--get", &key])?;
    }
    Ok(set.stdout_str().trim().to_string())
}

fn changed_below(
    ctx: &Ctx,
    module: &str,
    (rest, ignored): (&[String], &str),
) -> Result<Option<Vec<String>>> {
    if !ctx.sys.exists(&ctx.repo.join(module).join(".git")) {
        return Ok(None);
    }
    let untracked = match ignored {
        "all" | "dirty" => return Ok(Some(Vec::new())),
        "untracked" => "--untracked-files=no",
        _ => "--untracked-files=all",
    };
    let mut args = vec!["-C", module, "status", "--porcelain", "-z", "--no-renames"];
    args.extend([untracked, "--"]);
    args.extend(rest.iter().map(String::as_str));
    args.push(FINDER_FILES);
    let out = git(ctx, &args)?;
    if !out.ok() {
        return Ok(None);
    }
    let named = names(&out).into_iter();
    let named = named.filter_map(|entry| Some(format!("{module}/{}", entry.get(3..)?)));
    Ok(Some(named.filter(|path| !is_unfinished(path)).collect()))
}

pub(super) fn beside_managed(ctx: &Ctx, managed: &[String], paths: &[&str]) -> Result<Vec<Rule>> {
    if paths.is_empty() {
        return Ok(Vec::new());
    }
    let copy = ctx.sys.private_dir(&ctx.sys.temp_dir(), "rules")?;
    let found = asked_in(ctx, &copy, managed, paths);
    let _ = ctx.sys.remove_private_dir(&copy);
    found
}

fn asked_in(ctx: &Ctx, copy: &Path, managed: &[String], paths: &[&str]) -> Result<Vec<Rule>> {
    let (prefix, top) = (prefix(ctx), top_folder(ctx));
    for folder in folders_above(&prefix, managed) {
        let rel = Path::new(&folder).join(".gitignore");
        let from = top.join(&rel);
        if ctx.sys.is_symlink(&from) {
            continue;
        }
        if let Some(text) = ctx.sys.read(&from)? {
            ctx.sys.write(&copy.join(&rel), &text, None)?;
        }
    }
    let own = own_rules(ctx, &top)?;
    let own: Vec<&str> = own.iter().flat_map(|set| ["-c", set]).collect();
    let found = asked_with(ctx, copy, paths, &own)?;
    let copied = |rule: &Rule| is_copied(ctx, managed, &top.join(&rule.file));
    if !found.iter().any(copied) {
        return Ok(found);
    }
    asked_with(ctx, copy, paths, &["-c", "core.excludesFile=/dev/null"])
}

fn own_rules(ctx: &Ctx, top: &Path) -> Result<Option<String>> {
    let set = ["config", "--type=path", "--get", "core.excludesFile"];
    let set = Some(git(ctx, &set)?).filter(Output::ok);
    let file = set.map(|o| o.stdout_str().trim_end_matches('\n').to_string());
    let file = file.filter(|file| !file.is_empty());
    Ok(file.map(|file| format!("core.excludesFile={}", top.join(file).display())))
}

fn asked_with(ctx: &Ctx, copy: &Path, paths: &[&str], set: &[&str]) -> Result<Vec<Rule>> {
    let (prefix, top) = (prefix(ctx), top_folder(ctx));
    let git_dir = git(ctx, &["rev-parse", "--absolute-git-dir"])?;
    let git_dir = format!("--git-dir={}", git_dir.stdout_str().trim_end_matches('\n'));
    let place = copy.to_string_lossy();
    let work_tree = format!("--work-tree={place}");
    let ask = ["check-ignore", "--no-index", "-v", "-z", "--stdin"];
    let args = [&["-C", &*place], set, &[&git_dir, &work_tree], &ask].concat();
    let input: String = paths.iter().map(|p| format!("{prefix}{p}\0")).collect();
    let out = ctx.sys.run_input("git", &args, input.as_bytes())?;
    if out.code > 1 {
        bail!(
            "git could not determine which rules hide managed files: {}",
            out.stderr.trim()
        );
    }
    Ok(listed(&out, &prefix, &top))
}

fn listed(out: &Output, prefix: &str, top: &Path) -> Vec<Rule> {
    let said = out.stdout_str();
    let parts: Vec<&str> = said.split('\0').collect();
    let rules = parts.chunks(4).filter_map(|part| match part {
        [file, _, rule, path] if !rule.starts_with('!') => Some(Rule {
            path: path.strip_prefix(prefix)?.to_string(),
            rule: rule.to_string(),
            file: match Path::new(file).strip_prefix(top) {
                Ok(rel) => rel.to_string_lossy().into_owned(),
                Err(_) => file.to_string(),
            },
        }),
        _ => None,
    });
    rules.collect()
}

fn folders_above(prefix: &str, managed: &[String]) -> Vec<String> {
    let whole = |rel: &String| crate::areas::norm_rel(&format!("{prefix}{rel}"));
    let managed: Vec<String> = managed.iter().map(whole).collect();
    let mut above = vec![String::new()];
    for folder in &managed {
        for (end, _) in folder.match_indices('/') {
            let parent = folder[..end].to_string();
            let inside = managed.iter().any(|m| parent == *m || below(&parent, m));
            if !inside && !above.contains(&parent) {
                above.push(parent);
            }
        }
    }
    above
}
