use crate::areas::files::quoted_home;
use crate::commands;
use crate::copies::{self, Copy, Folder};
use crate::ctx::Ctx;
use crate::edit::{self, FileRemoval};
use crate::file_delete::{self, Delete};
use crate::machines::{agreed, saved};
use crate::model::EntryId;
use crate::only_copy::{self, OnlyCopies};
use crate::output::{n, shell_quote};
use crate::secrets;
use crate::state::State;
use crate::tomlutil::Layer;
use crate::trash;
use crate::ui::{self, Mark};
use crate::unicode::same;
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};

const SHOWN: usize = 20;

struct Held {
    rel: String,
    copy: Copy,
    decides: bool,
}

struct Removal<'a> {
    ctx: &'a Ctx<'a>,
    rel: String,
    to: Option<Layer>,
    delete: Option<Delete>,
    files: Vec<Held>,
    only: OnlyCopies,
}

fn is_below(folder: &str, file: &str) -> bool {
    let mut parts = file.split('/');
    let inside = folder
        .split('/')
        .all(|f| parts.next().is_some_and(|p| same(p, f)));
    inside && parts.next().is_some()
}

fn listed(ctx: &Ctx, to: Option<&Layer>) -> Result<Vec<(String, Layer)>> {
    let Some(layer) = to else {
        return Ok(copies::sources(ctx)?.into_iter().collect());
    };
    match copies::folder(ctx, &ctx.desired.files_dir, layer)? {
        Folder::Missing => Ok(Vec::new()),
        Folder::Linked(link) => bail!(
            "{} is a symbolic link inside the repository, and heimr removes nothing through it",
            link.display()
        ),
        Folder::Files(files) => Ok(files.into_iter().map(|f| (f, layer.clone())).collect()),
    }
}

fn held(ctx: &Ctx, folder: &str, to: Option<&Layer>) -> Result<Vec<Held>> {
    let mut out = Vec::new();
    for (rel, layer) in listed(ctx, to)? {
        if !is_below(folder, &rel) {
            continue;
        }
        let copy = copies::copy_in(ctx, &layer, &rel);
        if let Some(link) = &copy.link {
            bail!(
                "{} is a symbolic link inside the repository, and heimr removes nothing through it",
                link.display()
            );
        }
        let decides = copies::deciding(ctx, &rel).is_some_and(|c| c.layer == layer);
        out.push(Held { rel, copy, decides });
    }
    Ok(out)
}

pub fn remove(ctx: &Ctx, state: &mut State, rel: &str, wish: FileRemoval) -> Result<Option<i32>> {
    let rel = crate::folder_add::spelled(ctx, rel);
    let to = wish.to.map(|l| ctx.layer_from(l)).transpose()?;
    let files = held(ctx, &rel, to.as_ref())?;
    if files.is_empty() {
        return Ok(None);
    }
    let look =
        |files: &[Held]| only_copy::look(ctx, files.iter().map(|f| (f.rel.as_str(), &f.copy)));
    let only = look(&files);
    let mut removal = Removal {
        ctx,
        only,
        rel,
        to,
        delete: wish.delete,
        files,
    };
    if let Some(failure) = removal.refusal()? {
        ui::failure(&failure);
        return Ok(Some(2));
    }
    removal.show();
    let question = format!("Stop managing {} of ~/{}?", removal.count(), removal.rel);
    if !wish.yes {
        if !agreed(ctx, &question, &removal.command(removal.delete))? {
            return Ok(Some(2));
        }
        if let Some(failure) = removal.refusal()? {
            ui::failure(&failure);
            return Ok(Some(2));
        }
        let before = std::mem::replace(&mut removal.only, look(&removal.files));
        removal.only.tell_changed(ctx, &before);
    }
    removal.carry(state)?;
    ui::done(
        Mark::Ok,
        &format!(
            "Removed {} of ~/{} from the repository.",
            removal.count(),
            removal.rel
        ),
    );
    Ok(Some(0))
}

fn home(rel: &str) -> String {
    quoted_home(&format!("~/{rel}"))
}

pub(crate) fn command(rel: &str, to: Option<&str>, delete: Option<Delete>) -> String {
    let mut words = format!("heimr files remove {}", home(rel));
    if let Some(layer) = to {
        words.push_str(&format!(" --to {}", shell_quote(layer)));
    }
    if let Some(wish) = delete {
        words.push_str(" --delete");
        words.push_str(if wish.force { " --force" } else { "" });
    }
    words
}

impl Removal<'_> {
    fn count(&self) -> String {
        n(self.files.len(), "file", "files")
    }

    fn command(&self, delete: Option<Delete>) -> String {
        let to = self.to.as_ref().map(Layer::label);
        command(&self.rel, to.as_deref(), delete)
    }

    fn refused(&self, wish: Delete) -> Result<Vec<ui::Failure>> {
        let mut out = Vec::new();
        for file in &self.files {
            out.extend(file_delete::refusal(self.ctx, &file.rel, &file.copy, wish)?);
        }
        Ok(out)
    }

    fn refusal(&self) -> Result<Option<ui::Failure>> {
        let files = self.files.iter().map(|f| (f.rel.as_str(), &f.copy));
        if let Some(linked) = only_copy::linked(self.ctx, &self.rel, files) {
            return Ok(Some(linked));
        }
        let Some(wish) = self.delete else {
            return Ok(None);
        };
        let refused = self.refused(wish)?;
        if refused.is_empty() {
            return Ok(None);
        }
        let mut lines: Vec<String> = Vec::new();
        for line in refused.iter().map(|f| &f.what) {
            if !lines.contains(line) {
                lines.push(line.clone());
            }
        }
        let more = lines.len().saturating_sub(SHOWN);
        lines.truncate(SHOWN);
        if more > 0 {
            lines.push(format!("{} more like these", n(more, "file", "files")));
        }
        let reasons: BTreeSet<String> = refused.iter().flat_map(|f| f.why.clone()).collect();
        lines.extend(reasons);
        let force = Delete { force: true };
        let commands = if !wish.force && self.refused(force)?.is_empty() {
            vec![
                format!("heimr diff files {}", home(&self.rel)),
                self.command(Some(force)),
            ]
        } else {
            vec![self.command(None)]
        };
        Ok(Some(ui::Failure {
            what: format!("~/{} was not removed", self.rel),
            why: lines,
            commands,
        }))
    }

    fn show(&self) {
        let most = if ui::ui().wide { usize::MAX } else { SHOWN };
        let mut table = ui::Table::new(&["file", "layer"]);
        for file in self.files.iter().take(most) {
            table.row(vec![
                ui::flat(&format!("~/{}", file.rel)),
                file.copy.layer.label(),
            ]);
        }
        ui::table(&table);
        let more = self.files.len().saturating_sub(most);
        if more > 0 {
            ui::note(&format!("and {more} more; --wide shows all of them"));
        }
        ui::note(match self.delete {
            Some(_) => {
                "their copies are removed from the repository, and the files on this Mac are moved to the Trash"
            }
            None => "their copies are removed from the repository, and the files on this Mac remain",
        });
        only_copy::tell_other_links(self.ctx, self.files.iter().map(|f| &f.copy));
        self.only.tell();
        ui::blank();
    }

    fn delete_here(&self) -> Result<()> {
        let ctx = self.ctx;
        let here = |f: &&Held| ctx.sys.exists(&ctx.home.join(&f.rel));
        let here: Vec<&Held> = self.files.iter().filter(here).collect();
        if here.iter().any(|f| secrets::holds(ctx, &f.rel)) {
            ui::note("some of the files hold the values of their references, and these files remain in the Trash until it is emptied");
        }
        let paths: Vec<_> = here.iter().map(|f| ctx.home.join(&f.rel)).collect();
        trash::put(ctx, &paths)?;
        here.iter().for_each(|f| secrets::forget(ctx, &f.rel));
        Ok(())
    }

    fn carry(&self, state: &mut State) -> Result<()> {
        let ctx = self.ctx;
        if self.delete.is_some() {
            self.delete_here()?;
        }
        let mut failed = self.only.to_trash(ctx).err();
        let only = self.only.places(ctx);
        let (alone, rest): (Vec<&Held>, Vec<&Held>) =
            (self.files.iter()).partition(|file| only.contains(&file.copy.path));
        let mut gone = alone;
        gone.retain(|file| {
            !ctx.sys.exists(&file.copy.path) && !ctx.sys.is_symlink(&file.copy.path)
        });
        for file in rest {
            if failed.is_some() {
                break;
            }
            if let Err(e) = ctx.sys.remove(&file.copy.path) {
                failed = Some(e);
                break;
            }
            gone.push(file);
        }
        copies::clear_folders(ctx, gone.iter().map(|f| &f.copy));
        self.write(state, &gone)?;
        if let Some(e) = failed {
            let left = self.files.len() - gone.len();
            return Err(e).with_context(|| {
                format!(
                    "{} of ~/{} remain in the repository",
                    n(left, "file", "files"),
                    self.rel
                )
            });
        }
        self.tell(&gone);
        Ok(())
    }

    fn write(&self, state: &mut State, gone: &[&Held]) -> Result<()> {
        let ctx = self.ctx;
        let mut doc = ctx.load_doc()?;
        for file in gone {
            edit::undeclare_file(ctx, &mut doc, &file.rel, &file.copy.layer);
        }
        ctx.save_doc(&doc)?;
        let decided = gone.iter().filter(|f| f.decides);
        let ids: Vec<EntryId> = decided.map(|f| EntryId::File(f.rel.clone())).collect();
        ids.iter().for_each(|id| state.forget(&id.key()));
        commands::settle_files(ctx, state, &ids)?;
        state.save(ctx.sys)
    }

    fn tell(&self, gone: &[&Held]) {
        let ctx = self.ctx;
        let mut provided: BTreeSet<String> = BTreeSet::new();
        let mut macs: BTreeMap<String, usize> = BTreeMap::new();
        let mut still = 0;
        for file in gone {
            if let Some(copy) = copies::deciding(ctx, &file.rel) {
                provided.insert(copy.layer.label());
                still += 1;
            }
            for mac in file_delete::left_unmanaged(ctx, &file.rel, &file.copy.layer) {
                *macs.entry(mac).or_default() += 1;
            }
        }
        if still > 0 {
            let layers: Vec<String> = provided.into_iter().collect();
            ui::note(&format!(
                "{} still managed here, from {}",
                if still == 1 {
                    "1 file is".to_string()
                } else {
                    format!("{still} files are")
                },
                layers.join(", ")
            ));
        }
        let mut by_count: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (mac, count) in macs {
            by_count.entry(count).or_default().push(mac);
        }
        for (count, macs) in by_count.iter().rev() {
            if *count == gone.len() {
                file_delete::tell_elsewhere(macs, "files");
            } else {
                file_delete::tell_some_elsewhere(macs, *count);
            }
        }
        saved(ctx, "publishes the removal");
    }
}
