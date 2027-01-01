use crate::agent::listing;
use crate::areas::files;
use crate::copies::{self, Folder, LayerFolder};
use crate::ctx::{safe_rel, Ctx};
use crate::secrets::commands::{new_enough, NEEDS};
use crate::secrets::leftover;
use crate::secrets::seen::spelling;
use crate::secrets::template::{Flaw, Reference, Template, OPEN};
use crate::tomlutil::Layer;
use std::collections::{BTreeSet, HashMap, HashSet};

struct List {
    machine: String,
    files: Vec<String>,
    spelled: HashSet<String>,
}

fn lists(ctx: &Ctx) -> Vec<List> {
    let mut machines = ctx.config.managed_machines();
    if machines.is_empty() {
        machines.push(ctx.machine.clone());
    }
    machines
        .into_iter()
        .filter_map(|machine| {
            let files = ctx.config.desired_for(&machine).ok()?.files_secrets;
            let spelled = files.iter().map(|rel| spelling(rel)).collect();
            Some(List {
                machine,
                files,
                spelled,
            })
        })
        .collect()
}

struct Listed {
    with: Vec<String>,
    without: Vec<String>,
}

type Deciding = HashMap<(String, String), (usize, String)>;

fn deciding(ctx: &Ctx, folders: &[LayerFolder]) -> Deciding {
    let mut out = Deciding::new();
    for folder in folders {
        let Folder::Files(files) = &folder.folder else {
            continue;
        };
        for machine in &folder.readers {
            let chain = ctx.config.chain_for(machine);
            let Some(rank) = chain.iter().position(|l| *l == folder.layer) else {
                continue;
            };
            for rel in files {
                let best = (rank, folder.rel.clone());
                let held = out.entry((machine.clone(), spelling(rel)));
                let held = held.or_insert_with(|| best.clone());
                if held.0 < rank {
                    *held = best;
                }
            }
        }
    }
    out
}

fn using(deciding: &Deciding, folder: &LayerFolder, rel: &str, machines: &[String]) -> Vec<String> {
    let rel = spelling(rel);
    let other = |m: &String| {
        let own = deciding.get(&(m.clone(), rel.clone()));
        own.is_some_and(|(_, at)| *at != folder.rel)
    };
    machines.iter().filter(|m| !other(m)).cloned().collect()
}

fn readers(lists: &[List], folder: &LayerFolder, rel: &str) -> Listed {
    let rel = spelling(rel);
    let (with, without): (Vec<&List>, Vec<&List>) = lists
        .iter()
        .filter(|l| folder.readers.is_empty() || folder.readers.contains(&l.machine))
        .partition(|l| l.spelled.contains(&rel));
    let names = |of: Vec<&List>| of.into_iter().map(|l| l.machine.clone()).collect();
    Listed {
        with: names(with),
        without: names(without),
    }
}

pub enum Finding {
    Secret(String),
    Flaw(Flaw),
}

impl Finding {
    pub fn at(&self, file: &str) -> String {
        match self {
            Finding::Secret(why) => format!("{file} {why}"),
            Finding::Flaw(flaw) => flaw.at(file),
        }
    }
}

pub struct Audit<'a> {
    ctx: &'a Ctx<'a>,
    lists: Vec<List>,
    deciding: Deciding,
}

impl<'a> Audit<'a> {
    pub fn new(ctx: &'a Ctx<'a>) -> Self {
        let folders = copies::layer_folders(ctx).unwrap_or_default();
        Audit {
            ctx,
            lists: lists(ctx),
            deciding: deciding(ctx, &folders),
        }
    }

    pub fn problem(&self, folder: &LayerFolder, rel: &str, bytes: &[u8]) -> Option<String> {
        let at = format!("{}/{rel}", folder.rel);
        let plain = |why| {
            let at = self.ctx.repo.join(&at);
            format!(
                "files: {} {why}; remove it from the repository",
                at.display()
            )
        };
        self.finding(folder, rel, bytes).map(|found| match found {
            Finding::Secret(why) => plain(why),
            Finding::Flaw(flaw) => format!("files: {}", flaw.at(&at)),
        })
    }

    pub fn finding(&self, folder: &LayerFolder, rel: &str, bytes: &[u8]) -> Option<Finding> {
        let plain = || files::secret(rel, bytes).map(Finding::Secret);
        let flaw = |why| Finding::Flaw(Flaw { line: None, why });
        let listed = readers(&self.lists, folder, rel);
        if listed.with.is_empty() {
            return plain();
        }
        let template = match Template::of(bytes) {
            Ok(template) => template,
            Err(flaw) => return Some(Finding::Flaw(flaw)),
        };
        if !template.has_references() {
            let using = using(&self.deciding, folder, rel, &listed.with);
            let listed = (!using.is_empty()).then(|| {
                flaw(format!(
                    "is listed under files.secrets for {} and holds no reference; put one in, or remove it from the list",
                    listing(&using)
                ))
            });
            return plain().or(listed);
        }
        leftover::exposed(rel, &template).map(flaw)
    }

    pub fn unmanaged(&self, folders: &[LayerFolder]) -> Vec<String> {
        let names: BTreeSet<&String> = self.lists.iter().flat_map(|l| &l.files).collect();
        let unmanaged = names
            .into_iter()
            .filter_map(|rel| {
                if !safe_rel(rel) {
                    return Some(format!(
                        "files.secrets lists {rel:?}, which is not a path inside the home folder"
                    ));
                }
                if let Some(repo) = super::clone_around(self.ctx, rel) {
                    return Some(format!(
                        "files.secrets lists {rel}, which lies inside the repository {}, and heimr writes no secret there; remove it from the list",
                        repo.display()
                    ));
                }
                let held = folders
                    .iter()
                    .filter(|f| matches!(f.folder, Folder::Files(_)))
                    .any(|f| self.ctx.sys.exists(&self.ctx.repo.join(&f.rel).join(rel)));
                (!held).then(|| {
                    format!(
                        "files.secrets lists {rel}, and heimr does not manage that file; `heimr files add` takes it in, or remove it from the list"
                    )
                })
            });
        unmanaged.chain(no_references(self.ctx)).collect()
    }
}

fn no_references(ctx: &Ctx) -> BTreeSet<String> {
    let layers = ctx.config.all_layers();
    let files = layers.iter().filter_map(|(_, l)| l.files.as_ref());
    let named = files.flat_map(|f| &f.not_secret);
    named
        .filter_map(|name| {
            let why = Reference::parse(name.strip_prefix('-').unwrap_or(name)).err()?;
            Some(format!("files.not_secret takes only references: {why}"))
        })
        .collect()
}

pub fn notes(ctx: &Ctx) -> Vec<String> {
    let lists = lists(ctx);
    let mut out: Vec<String> = super::trouble(ctx).into_iter().collect();
    let folders = copies::layer_folders(ctx).unwrap_or_default();
    let deciding = deciding(ctx, &folders);
    let old = !new_enough(ctx.config.requires());
    for folder in &folders {
        let Folder::Files(files) = &folder.folder else {
            continue;
        };
        for rel in files {
            let at = format!("{}/{rel}", folder.rel);
            let listed = readers(&lists, folder, rel);
            let unused = folder.readers.is_empty() && matches!(folder.layer, Layer::Profile(_));
            if unused || copies::repo_link(ctx, &at).is_some() {
                continue;
            }
            let bytes = ctx.sys.read(&ctx.repo.join(&at)).ok().flatten();
            if old
                && bytes
                    .as_deref()
                    .is_some_and(|b| files::login_in_a_variable(rel, b))
            {
                out.push(format!(
                    "{at} has a variable or command where a login would be, and a heimr before {NEEDS} refuses the file for that; set requires = \"{NEEDS}\" under [heimr]"
                ));
            }
            let marked = |b: &[u8]| b.windows(OPEN.len()).any(|w| w == OPEN.as_bytes());
            let without = using(&deciding, folder, rel, &listed.without);
            if !without.is_empty() && bytes.is_some_and(|b| marked(&b)) {
                out.push(format!(
                    "{at} holds {}…, but files.secrets does not list {rel} for {}, so heimr writes that text as it stands",
                    OPEN,
                    listing(&without)
                ));
            }
            out.extend(open_mode(ctx, folder, rel, &listed.with));
        }
    }
    out
}

fn open_mode(ctx: &Ctx, folder: &LayerFolder, rel: &str, listed: &[String]) -> Option<String> {
    if listed.is_empty() {
        return None;
    }
    let mode = ctx
        .config
        .raw_layer(&folder.layer)?
        .files
        .as_ref()?
        .mode
        .get(rel)?;
    let parsed = files::parse_mode(mode).filter(|m| m & 0o077 != 0)?;
    Some(format!(
        "files.mode gives {rel} the mode {mode}; a file with references is written with {:o}, so that only its owner can read it",
        super::private_mode(Some(parsed))
    ))
}
