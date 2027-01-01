use super::*;
use crate::base::BASE_FILE;
use crate::copies::LayerFolder;
use crate::secrets::seen::{spelling, Seen};
use crate::secrets::template::{
    placeholders, CLOSE, LARGEST_COPY, LINE_ENDS, OPEN, SHORTEST_VALUE,
};
use crate::secrets::upkeep::{Audit, Finding};

const AT_ONCE: usize = 100;
const CONFIG: [&str; 2] = [CONFIG_FILE, BASE_FILE];
const INDEX_OF_NAMED_PATHS: &str = "next-index-";

struct Changed {
    path: String,
    before: Option<String>,
    now: String,
}

fn git(ctx: &Ctx, args: &[&str]) -> Option<Vec<u8>> {
    let dir = ctx.repo.to_string_lossy();
    let out = ctx.sys.run("git", &[&["-C", &*dir], args].concat()).ok()?;
    out.ok().then_some(out.stdout)
}

fn merging(ctx: &Ctx) -> bool {
    crate::repo::left_open(ctx.sys, &ctx.repo, "MERGE_HEAD")
}

fn here(ctx: &Ctx, path: &str) -> Option<Vec<u8>> {
    ctx.sys.read(&ctx.repo.join(path)).ok().flatten()
}

fn in_index(ctx: &Ctx, path: &str) -> Option<Vec<u8>> {
    git(ctx, &["show", &format!(":./{path}")])
}

fn plain_file(mode: &str) -> bool {
    mode.trim_start_matches(':').starts_with("100")
}

fn changed_since(ctx: &Ctx, rev: Option<&str>) -> Option<Vec<Changed>> {
    let mut args = vec![
        "diff",
        "--cached",
        "--raw",
        "-z",
        "--no-abbrev",
        "--no-renames",
        "--no-ext-diff",
        "--diff-filter=AMT",
        "--relative",
    ];
    args.extend(rev);
    let told = String::from_utf8_lossy(&git(ctx, &args)?).into_owned();
    let mut parts = told.split('\0');
    let mut out = Vec::new();
    while let (Some(about), Some(path)) = (parts.next(), parts.next()) {
        let about: Vec<&str> = about.split(' ').collect();
        let [mode_before, mode, before, now, _] = about[..] else {
            continue;
        };
        if plain_file(mode) {
            out.push(Changed {
                path: path.to_string(),
                before: plain_file(mode_before).then(|| before.to_string()),
                now: now.to_string(),
            });
        }
    }
    Some(out)
}

fn changed(ctx: &Ctx) -> Result<Vec<Changed>> {
    let mut out = match changed_since(ctx, None) {
        Some(changed) => changed,
        None if crate::repo::is_git(ctx.sys, &ctx.repo) => bail!("Git does not list them"),
        None => Vec::new(),
    };
    let theirs = merging(ctx).then(|| changed_since(ctx, Some("MERGE_HEAD")));
    if let Some(theirs) = theirs.flatten() {
        out.retain(|c| theirs.iter().any(|t| t.path == c.path));
    }
    Ok(out)
}

pub(crate) fn contents(ctx: &Ctx, ids: &[&str]) -> Result<HashMap<String, Vec<u8>>> {
    let held = crate::last_commit::objects(ctx, ids)?;
    match ids.iter().find(|id| !held.contains_key(**id)) {
        Some(id) => bail!("Git did not give out the staged content {id}"),
        None => Ok(held),
    }
}

fn texts_in(ctx: &Ctx, rev: &str) -> Vec<String> {
    let args = ["ls-tree", "-r", "-l", "-z", "--full-tree", rev];
    let told = git(ctx, &args).unwrap_or_default();
    let told = String::from_utf8_lossy(&told);
    let id = |entry: &str| {
        let about: Vec<&str> = entry.split('\t').next()?.split_whitespace().collect();
        let [mode, _, id, size] = about[..] else {
            return None;
        };
        let small = size.parse().is_ok_and(|size: usize| size <= LARGEST_COPY);
        (plain_file(mode) && small).then(|| id.to_string())
    };
    let ids: HashSet<String> = told.split('\0').filter_map(id).collect();
    ids.into_iter().collect()
}

fn committed(ctx: &Ctx, wanted: &HashSet<&str>) -> HashSet<String> {
    let mut found = HashSet::new();
    let merged = merging(ctx).then_some("MERGE_HEAD");
    for rev in ["HEAD"].into_iter().chain(merged) {
        for some in texts_in(ctx, rev).chunks(AT_ONCE) {
            if found.len() == wanted.len() {
                return found;
            }
            let ids: Vec<&str> = some.iter().map(String::as_str).collect();
            for data in contents(ctx, &ids).unwrap_or_default().values() {
                let text = String::from_utf8_lossy(data);
                let lines = text.split(LINE_ENDS).filter(|line| wanted.contains(line));
                found.extend(lines.map(String::from));
            }
        }
    }
    found
}

fn inside(folder: &str, path: &str) -> Option<String> {
    let mut parts = path.split('/');
    for name in folder.split('/').filter(|p| !p.is_empty()) {
        if spelling(parts.next()?) != spelling(name) {
            return None;
        }
    }
    let rest: Vec<&str> = parts.collect();
    (!rest.is_empty()).then(|| rest.join("/"))
}

fn unescaped(line: &str) -> String {
    let mut chars = line.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        let escaped = chars.next_if(|next| c == '\\' && !next.is_alphanumeric());
        out.push(escaped.unwrap_or(c));
    }
    out
}

fn texts_in_data(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    for bytes in crate::values::data_in_line(line) {
        let text = String::from_utf8_lossy(&bytes);
        out.extend(text.split(LINE_ENDS).map(String::from));
    }
    out
}

fn standing_alone(line: &str, length: usize) -> Vec<&str> {
    let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let places = line.char_indices().map(|(at, _)| at);
    let places: Vec<usize> = places.chain([line.len()]).collect();
    let ends = places.windows(length + 1).map(|w| (w[0], w[length]));
    ends.filter(|(from, _)| !word(line[..*from].chars().next_back()))
        .filter(|(_, to)| !word(line[*to..].chars().next()))
        .map(|(from, to)| &line[from..to])
        .collect()
}

fn without_an_end(part: &str) -> [&str; 2] {
    let (mut first, mut last) = (part.chars(), part.chars());
    first.next();
    last.next_back();
    [first.as_str(), last.as_str()]
}

pub struct StagedProblem {
    pub text: String,
    pub secret: Option<(String, String)>,
}

struct Suspect {
    path: String,
    id: String,
    lines: Vec<String>,
    named: Vec<String>,
    config: Vec<ConfigLine>,
}

fn unmarked(lines: &[ConfigLine]) -> String {
    let lines: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    lines.join("\n")
}

struct Look<'a> {
    ctx: &'a Ctx<'a>,
    own: &'a Ctx<'a>,
    here: Audit<'a>,
    staged: Audit<'a>,
    folders: Vec<LayerFolder>,
    seen: Seen<'a>,
    last: Option<Config>,
    same_config: bool,
    named_paths: bool,
}

fn names_plist(config: &Config, path: &str) -> bool {
    let layers = config.all_layers();
    let mut named = layers.iter().flat_map(|(_, l)| {
        let terminal = l.terminal.iter().map(|t| &t.plist);
        l.defaults_whole.values().chain(terminal)
    });
    named.any(|rel| spelling(&areas::norm_rel(rel)) == spelling(path))
}

fn only_named_paths(ctx: &Ctx) -> bool {
    let index = ctx.sys.env_var("GIT_INDEX_FILE").map(PathBuf::from);
    let name = index.as_deref().and_then(Path::file_name);
    name.is_some_and(|n| n.to_string_lossy().starts_with(INDEX_OF_NAMED_PATHS))
}

impl<'a> Look<'a> {
    fn new(ctx: &'a Ctx<'a>, own: Option<&'a Ctx<'a>>) -> Self {
        let staged = own.unwrap_or(ctx);
        let same = |file: &&str| in_index(ctx, file) == here(ctx, file);
        Look {
            ctx,
            own: staged,
            here: Audit::new(ctx),
            staged: Audit::new(staged),
            folders: crate::copies::layer_folders(staged).unwrap_or_default(),
            seen: Seen::open(ctx),
            last: crate::repo::config_of_the_last_commit(ctx.sys, &ctx.repo),
            same_config: own.is_none() || CONFIG.iter().all(same),
            named_paths: only_named_paths(ctx),
        }
    }

    fn finding(&self, audit: &Audit, path: &str, bytes: &[u8]) -> Option<Finding> {
        let in_layer = self.folders.iter().find_map(|folder| {
            let rel = inside(&folder.rel, path)?;
            audit.finding(folder, &rel, bytes)
        });
        in_layer.or_else(|| self.in_no_layer(path, bytes).map(Finding::Secret))
    }

    fn is_plist(&self, path: &str) -> bool {
        let last = self.last.iter();
        let mut configs = last.chain([&self.own.config]);
        configs.any(|config| names_plist(config, path))
    }

    fn in_no_layer(&self, path: &str, bytes: &[u8]) -> Option<String> {
        if self.is_plist(path) {
            return files::key_or_token_in_plist(bytes);
        }
        let taken = !self.of_a_layer(path) && self.below_files(path);
        taken.then(|| files::key_or_token(bytes)).flatten()
    }

    fn of_a_layer(&self, path: &str) -> bool {
        self.folders.iter().any(|f| inside(&f.rel, path).is_some())
    }

    fn below_files(&self, path: &str) -> bool {
        let dirs = self.own.config.files_dirs();
        let usable = |dir: &&str| crate::copies::dir_problem(dir).is_none();
        let dirs = dirs.iter().map(|(dir, _)| dir.as_str()).filter(usable);
        let mut dirs = dirs.chain(["files"]);
        dirs.any(|dir| inside(dir, path).is_some())
    }

    fn command(&self, what: &str, paths: &[&str]) -> String {
        let repo = self.ctx.sys.resolve(&self.ctx.repo);
        let repo = files::quoted_home(&ui::tilde(&self.ctx.home, &repo));
        let paths = paths.iter().map(|p| crate::output::shell_quote(p));
        let words: Vec<String> = std::iter::once(what.to_string()).chain(paths).collect();
        format!("`git -C {repo} {}`", words.join(" "))
    }

    fn add(&self, path: &str) -> String {
        self.command("add", &[path])
    }

    fn with_config(&self, path: &str) -> String {
        if !self.named_paths {
            let add = self.add(CONFIG_FILE);
            return format!("{add} stages the {CONFIG_FILE} it belongs to");
        }
        let commit = self.command("commit", &[path, CONFIG_FILE]);
        format!("{commit} commits it with the {CONFIG_FILE} it belongs to")
    }

    fn unnamed(&self, path: &str) -> String {
        let remove = self.command("rm --cached", &[path]);
        format!("{CONFIG_FILE} no longer names it, and {remove} removes the file from the repository and leaves it here")
    }

    fn by_hand(&self) -> String {
        match self.ctx.sys.env_var("GIT_INDEX_FILE") {
            Some(_) => "repeat the commit with --no-verify".to_string(),
            None => format!("commit with {}", self.command("commit --no-verify", &[])),
        }
    }

    fn filtered(&self, path: &str) -> bool {
        let told = git(self.ctx, &["check-attr", "-z", "filter", "--", path]);
        let told = String::from_utf8_lossy(&told.unwrap_or_default()).into_owned();
        let value = told.split('\0').nth(2).unwrap_or("unspecified");
        !["unspecified", "unset"].contains(&value)
    }

    fn problem(&self, path: &str, bytes: &[u8]) -> Option<(String, bool)> {
        let here = here(self.ctx, path);
        let same = here.as_deref() == Some(bytes);
        let plist = self.is_plist(path);
        let named = names_plist(&self.ctx.config, path);
        let checked = named || self.in_no_layer(path, bytes).is_none();
        if same && self.same_config && checked {
            return None;
        }
        let found = self.finding(&self.staged, path, bytes)?;
        if self.filtered(path) && !plist && files::key_or_token(bytes).is_none() {
            return None;
        }
        let fine = |bytes: &[u8]| self.finding(&self.here, path, bytes).is_none();
        let secret = matches!(found, Finding::Secret(_));
        let unlisted = same && fine(bytes) && secret && !placeholders(bytes).is_empty();
        let (what, way) = if same && fine(bytes) {
            let what = match unlisted {
                true => format!("{path} holds references, and the staged {CONFIG_FILE} does not list it under files.secrets"),
                false => found.at(path),
            };
            (what, self.with_config(path))
        } else if here.is_none_or(|here| fine(&here)) {
            let way = format!(
                "the file has changed since, and {} stages it as it is now",
                self.add(path)
            );
            (found.at(path), way)
        } else if same && plist && !named && !self.of_a_layer(path) && !self.below_files(path) {
            (found.at(path), self.unnamed(path))
        } else {
            let way = format!("remove it from the file, then run {}", self.add(path));
            (found.at(path), way)
        };
        Some((format!("staged {what}; {way}"), secret && !unlisted))
    }

    fn values_in(&self, file: &Suspect) -> Vec<String> {
        let bare = |line: &String| {
            let each = file.named.iter();
            each.fold(line.clone(), |text, name| text.replace(name, "\0"))
        };
        let mut lines: Vec<String> = file.lines.iter().map(bare).collect();
        let escaped = lines.iter().filter(|line| line.contains('\\'));
        lines.extend(escaped.map(|line| unescaped(line)).collect::<Vec<_>>());
        if CONFIG.contains(&file.path.as_str()) {
            lines.extend(file.lines.iter().flat_map(|line| texts_in_data(line)));
        }
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let own = self.folders.iter().find_map(|f| inside(&f.rel, &file.path));
        let mut names = self.seen.found(own.as_deref(), &lines, &[]);
        let named = |name: &String| file.named.contains(&format!("{OPEN}{name}{CLOSE}"));
        if names.iter().any(named) {
            let mut telling = self.seen.found(None, &lines, &[]);
            telling.extend(self.short_and_alone(own.as_deref(), &lines));
            names.retain(|name| !named(name) || telling.contains(name));
        }
        names
    }

    fn short_and_alone(&self, own: Option<&str>, lines: &[&str]) -> Vec<String> {
        let exactly = |length: usize| {
            let parts = lines.iter().flat_map(|line| standing_alone(line, length));
            let parts: Vec<&str> = parts.collect::<HashSet<_>>().into_iter().collect();
            let shorter: Vec<&str> = parts.iter().flat_map(|p| without_an_end(p)).collect();
            let within = self.seen.found(own, &shorter, &[]);
            let mut names = self.seen.found(own, &parts, &[]);
            names.retain(|name| !within.contains(name));
            names
        };
        (1..SHORTEST_VALUE).flat_map(exactly).collect()
    }

    fn suspect(&self, path: &str, bytes: &[u8], before: &[u8]) -> Option<Suspect> {
        let mut text = String::from_utf8_lossy(bytes);
        let mut before = String::from_utf8_lossy(before);
        let mut config = Vec::new();
        if CONFIG.contains(&path) {
            before = format!("{before}\n{}", unmarked(&config_lines(&before))).into();
            config = config_lines(&text);
            text = unmarked(&config).into();
        }
        let lines = secrets::lines_beyond(&before, &text).into_iter();
        let file = Suspect {
            path: path.to_string(),
            id: String::new(),
            lines: lines.map(String::from).collect(),
            named: placeholders(bytes),
            config,
        };
        (!self.values_in(&file).is_empty()).then_some(file)
    }

    fn is_catalog(&self, path: &str) -> bool {
        let named = crate::docs::catalog_path(self.own);
        named.is_ok_and(|(catalog, _)| spelling(&catalog) == spelling(path))
    }

    fn values_among(&self, path: &str, lines: &[&str]) -> Vec<String> {
        self.values_in(&Suspect {
            path: path.to_string(),
            id: String::new(),
            lines: lines.iter().map(|line| line.to_string()).collect(),
            named: Vec::new(),
            config: Vec::new(),
        })
    }

    fn how_to_mark(&self, file: &Suspect) -> String {
        let holds = |part: &str| !self.values_among(&file.path, &[part]).is_empty();
        let mut lines = file.config.iter();
        let found = lines.find(|line| file.lines.contains(&line.text) && holds(&line.text));
        match found {
            Some(line) => line.how_to_mark(holds),
            None => format!("end the line with {NOT_A_SECRET}"),
        }
    }

    fn without_generated(&self, file: &mut Suspect) {
        let Ok(text) = crate::docs::generate(self.own) else {
            return;
        };
        let written: HashSet<&str> = text.lines().collect();
        let config = CONFIG.map(|name| in_index(self.ctx, name).unwrap_or_default());
        let config = config.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        let lines: Vec<&str> = config.iter().flat_map(|text| text.lines()).collect();
        let checked = self.values_among(CONFIG_FILE, &lines);
        let from_config = |line: &str| {
            let names = self.values_among(&file.path, &[line]);
            names.iter().all(|name| checked.contains(name))
        };
        file.lines
            .retain(|line| !(written.contains(line.as_str()) && from_config(line)));
    }

    fn filled_in(&self, mut suspects: Vec<Suspect>) -> Vec<StagedProblem> {
        let catalogs = suspects.iter_mut().filter(|f| self.is_catalog(&f.path));
        catalogs.for_each(|file| self.without_generated(file));
        let lines = suspects.iter().flat_map(|file| &file.lines);
        let known = committed(self.ctx, &lines.map(String::as_str).collect());
        let told = |mut file: Suspect| {
            file.lines.retain(|line| !known.contains(line));
            let text = self.told(&file, &self.values_in(&file))?;
            let secret = Some((file.id, file.path));
            Some(StagedProblem { text, secret })
        };
        suspects.into_iter().filter_map(told).collect()
    }

    fn told(&self, file: &Suspect, names: &[String]) -> Option<String> {
        let path = file.path.as_str();
        if names.is_empty() {
            return None;
        }
        let what = format!(
            "staged {path} holds a value heimr knows for {}",
            crate::agent::listing(names)
        );
        let (add, by_hand) = (self.add(path), self.by_hand());
        let for_good = format!(
            "{by_hand} if it is no secret, and {} in files.not_secret in {CONFIG_FILE} lets it pass permanently",
            crate::agent::listing(names)
        );
        if CONFIG.contains(&path) {
            let mark = self.how_to_mark(file);
            return Some(format!(
                "{what}; remove it from the file and run {add}, or {mark} if it is no secret"
            ));
        }
        if !self.is_catalog(path) {
            return Some(format!(
                "{what}; remove it from the file and run {add}, or {for_good}"
            ));
        }
        if in_index(self.ctx, CONFIG_FILE) != here(self.ctx, CONFIG_FILE) {
            return Some(format!("{what}; {}", self.with_config(path)));
        }
        Some(format!("{what}; heimr writes this file, so take the value out where it comes from, then run `heimr docs` and {add}, or {for_good}"))
    }
}

fn staged_config<'a>(ctx: &Ctx<'a>) -> Result<Option<Ctx<'a>>> {
    let dir = ctx.repo.to_string_lossy();
    let ask = |args: &[&str]| ctx.sys.run("git", &[&["-C", &*dir], args].concat());
    let shown = ask(&["show", &format!(":./{CONFIG_FILE}")])?;
    if !shown.ok() {
        let tracked = match ask(&["ls-files", "--", CONFIG_FILE])? {
            listed if listed.ok() => !listed.stdout.is_empty(),
            _ => crate::repo::is_git(ctx.sys, &ctx.repo),
        };
        if tracked {
            let why = shown.stderr.trim();
            bail!("Git does not give out the staged {CONFIG_FILE} ({why})");
        }
        return Ok(None);
    }
    let own = || {
        let base = crate::base::in_repo(ctx.sys, &ctx.repo, "").ok()?;
        let config = Config::parse(&shown.stdout_str()).ok()?;
        ctx.with_config(config.with_base(base)).ok()
    };
    Ok(own())
}

impl Look<'_> {
    fn problems(&self, some: &[Changed]) -> Result<(Vec<StagedProblem>, Vec<Suspect>)> {
        let before = some.iter().filter_map(|c| c.before.as_deref());
        let ids: Vec<&str> = some.iter().map(|c| c.now.as_str()).chain(before).collect();
        let held = contents(self.ctx, &ids)?;
        let content = |id: &str| held.get(id).map(Vec::as_slice).unwrap_or_default();
        let (mut out, mut suspects) = (Vec::new(), Vec::new());
        for c in some {
            let (path, bytes) = (c.path.as_str(), content(&c.now));
            let found = |text, secret: bool| StagedProblem {
                text,
                secret: secret.then(|| (c.now.clone(), c.path.clone())),
            };
            if CONFIG.contains(&path) && here(self.ctx, path).as_deref() != Some(bytes) {
                let text = String::from_utf8_lossy(bytes);
                let texts = secrets_in(&format!("staged {path}"), &text).into_iter();
                out.extend(texts.map(|text| found(text, true)));
            }
            let before = c.before.as_deref().map(content).unwrap_or_default();
            match self.problem(path, bytes) {
                Some((text, secret)) => out.push(found(text, secret)),
                None => suspects.extend(self.suspect(path, bytes, before).map(|file| Suspect {
                    id: c.now.clone(),
                    ..file
                })),
            }
        }
        Ok((out, suspects))
    }

    fn all(&self, changed: &[Changed]) -> Vec<StagedProblem> {
        let (mut out, mut suspects) = (Vec::new(), Vec::new());
        for some in changed.chunks(AT_ONCE) {
            match self.problems(some) {
                Ok((found, more)) => {
                    out.extend(found);
                    suspects.extend(more);
                }
                Err(why) => out.push(unchecked(&why)),
            }
        }
        if !suspects.is_empty() {
            out.extend(self.filled_in(suspects));
        }
        out
    }
}

fn unchecked(why: &anyhow::Error) -> StagedProblem {
    StagedProblem {
        text: format!("the staged files could not be checked: {why:#}"),
        secret: None,
    }
}

pub fn values_brought_in(
    ctx: &Ctx,
    path: &str,
    (before, now): (&[u8], &[u8]),
) -> Option<(Vec<String>, String)> {
    let look = Look::new(ctx, None);
    let mut file = look.suspect(path, now, before)?;
    let known = committed(ctx, &file.lines.iter().map(String::as_str).collect());
    file.lines.retain(|line| !known.contains(line));
    let names = look.values_in(&file);
    (!names.is_empty()).then(|| (names, look.how_to_mark(&file)))
}

pub fn staged_secrets(ctx: &Ctx) -> Vec<StagedProblem> {
    let staged = || Ok((staged_config(ctx)?, changed(ctx)?));
    match staged() {
        Ok((_, changed)) if changed.is_empty() => Vec::new(),
        Ok((own, changed)) => {
            let mut problems = Look::new(ctx, own.as_ref()).all(&changed);
            let unsure = secrets::trouble(ctx);
            problems.extend(unsure.map(|why| StagedProblem {
                text: format!(
                    "the staged files could not be checked for values of references: {why}"
                ),
                secret: None,
            }));
            problems
        }
        Err(why) => vec![unchecked(&why)],
    }
}
