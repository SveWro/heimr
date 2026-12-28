mod rules;
mod walk;

use crate::areas::files::{self, quoted_home};
use crate::copies::{self, Beside};
use crate::ctx::Ctx;
use crate::edit::{self, FileOptions};
use crate::machines::{agreed, saved};
use crate::model::{EntryId, Val};
use crate::output::{n, shell_quote};
use crate::state::State;
use crate::tomlutil::Layer;
use crate::ui::{self, Mark};
use anyhow::{bail, Context, Result};
use rules::{in_notes, pattern_for, refused, Excludes, CACHE_TAG, MADE_AGAIN, OWN_NOTES};
use std::path::{Path, PathBuf};
use walk::{Collected, Found, Walk, MOST_BYTES, MOST_FILES};

const SHOWN: usize = 20;
const NAMED: usize = 6;

struct Folder<'a> {
    ctx: &'a Ctx<'a>,
    rel: &'a str,
    options: FileOptions<'a>,
    to: Option<Layer>,
}

fn for_one_file(options: &FileOptions) -> Result<()> {
    let given = [
        (options.mode.is_some(), "--mode"),
        (options.early, "--early"),
        (!options.secrets.is_empty(), "--secret"),
        (options.plain, "--plain"),
        (options.allow_text, crate::secrets::ALLOW_TEXT),
    ];
    match given.iter().find(|(given, _)| *given) {
        Some((_, flag)) => Err(ui::wrong_use(format!(
            "{flag} counts for one file, and this is a folder; add the folder without it, then the file by its name with {flag}"
        ))),
        None => Ok(()),
    }
}

fn behind(ctx: &Ctx, rel: &str) -> Option<String> {
    let end = ctx.sys.resolve(&ctx.home.join(rel));
    let end = end.strip_prefix(ctx.sys.resolve(&ctx.home)).ok()?;
    Some(end.to_string_lossy().into_owned())
}

fn notes(ctx: &Ctx) -> Vec<PathBuf> {
    let files = crate::uninstall::files_beside(ctx);
    files.iter().map(|path| ctx.sys.resolve(path)).collect()
}

pub fn refuse_notes(ctx: &Ctx, rel: &str) -> Result<()> {
    let end = ctx.sys.resolve(&ctx.home.join(rel));
    let own = in_notes(rel)
        || behind(ctx, rel).is_some_and(|end| in_notes(&end))
        || notes(ctx).iter().any(|own| end.starts_with(own));
    if own {
        bail!("heimr does not take ~/{rel}: {OWN_NOTES}");
    }
    Ok(())
}

fn refuse(ctx: &Ctx, rel: &str) -> Result<()> {
    let tagged = ctx.sys.exists(&ctx.home.join(rel).join(CACHE_TAG));
    let why = refused(rel).or_else(|| refused(&behind(ctx, rel)?));
    match why.or(tagged.then(|| MADE_AGAIN.into())) {
        Some(why) => bail!("heimr does not take the folder ~/{rel}: {why}"),
        None => Ok(()),
    }
}

pub(crate) fn spelled(ctx: &Ctx, rel: &str) -> String {
    let end = ctx.sys.resolve(&ctx.home.join(rel));
    let end = end.strip_prefix(ctx.sys.resolve(&ctx.home)).ok();
    end.and_then(|end| end.to_str())
        .filter(|end| end.to_lowercase() == rel.to_lowercase())
        .unwrap_or(rel)
        .to_string()
}

pub fn add(
    ctx: &Ctx,
    state: &mut State,
    rel: &str,
    options: FileOptions,
    to: Option<&str>,
) -> Result<i32> {
    for_one_file(&options)?;
    refuse(ctx, rel)?;
    let rel = &spelled(ctx, rel);
    let to = to.map(|l| ctx.layer_from(l)).transpose()?;
    let folder = Folder {
        ctx,
        rel,
        options,
        to,
    };
    let found = folder.collect()?;
    if let Some(code) = folder.stops(&found) {
        return Ok(code);
    }
    folder.show(&found);
    folder.tell(&found);
    if found.fresh.is_empty() {
        ui::done(Mark::Skip, &format!("Nothing new in ~/{rel}."));
        return Ok(0);
    }
    let files = n(found.fresh.len(), "file", "files");
    let label = folder.layer().label();
    if !options.yes {
        ui::blank();
        let question = format!("Add {files} ({}) to {label}?", size(found.bytes));
        if !agreed(ctx, &question, &folder.command(&[]))? {
            return Ok(2);
        }
    }
    folder.write(state, &found.fresh)?;
    folder.after(&found);
    let place = format!("{}/{rel}", copies::layer_rel(ctx, &folder.layer()));
    let are = if found.fresh.len() == 1 { "is" } else { "are" };
    ui::done(
        Mark::Ok,
        &format!("{files} of ~/{rel} {are} now managed ({place})."),
    );
    Ok(0)
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=999 => n(bytes as usize, "byte", "bytes"),
        1_000..=999_999 => format!("{} kB", bytes.div_ceil(1000)),
        _ => format!("{:.1} MB", bytes as f64 / 1e6),
    }
}

fn some_of(names: &[String]) -> String {
    let most = if ui::ui().wide { names.len() } else { NAMED };
    let mut text = names[..names.len().min(most)].join(", ");
    if names.len() > most {
        text.push_str(&format!(" and {} more", names.len() - most));
    }
    text
}

impl Folder<'_> {
    fn layer(&self) -> Layer {
        self.to.clone().unwrap_or(Layer::Shared)
    }

    fn home(&self) -> String {
        quoted_home(&format!("~/{}", self.rel))
    }

    fn command(&self, more: &[String]) -> String {
        let mut words = format!("heimr files add {}", self.home());
        if self.options.follow {
            words.push_str(" --follow");
        }
        for pattern in self.options.exclude.iter().chain(more) {
            let sign = if pattern.starts_with('-') { '=' } else { ' ' };
            words.push_str(&format!(" --exclude{sign}{}", shell_quote(pattern)));
        }
        if let Some(layer) = &self.to {
            words.push_str(&format!(" --to {}", shell_quote(&layer.label())));
        }
        words
    }

    fn collect(&self) -> Result<Collected> {
        let beside = Beside::of(self.ctx, &self.layer());
        if let Some(why) = beside.folder(self.rel) {
            bail!("~/{} was not added: {why}", self.rel);
        }
        if self
            .ctx
            .sys
            .list_dir(&self.ctx.home.join(self.rel))
            .is_err()
        {
            bail!(
                "heimr cannot read the folder ~/{}, and nothing was added; when macOS keeps it from the terminal, Full Disk Access for the terminal, in System Settings under Privacy & Security, opens it",
                self.rel
            );
        }
        let mut walk = Walk {
            ctx: self.ctx,
            root: self.rel,
            to: self.to.as_ref(),
            follow: self.options.follow,
            notes: notes(self.ctx),
            excludes: Excludes::of(self.options.exclude)?,
            beside,
            out: Collected::default(),
        };
        let reading = ui::Spinner::start(&format!("reading ~/{}", self.rel));
        walk.folder(self.rel);
        reading.stop();
        let unused = walk.excludes.unused();
        if !walk.out.too_much && !unused.is_empty() {
            return Err(ui::wrong_use(format!(
                "nothing in ~/{} is called {}, so --exclude leaves out nothing there; nothing was added",
                self.rel,
                unused.join(" or ")
            )));
        }
        Ok(walk.out)
    }

    fn stops(&self, found: &Collected) -> Option<i32> {
        if found.too_much {
            ui::failure(&ui::Failure {
                what: format!("~/{} was not added", self.rel),
                why: vec![format!(
                    "more is new there than heimr takes at once, which is {MOST_FILES} files or {}; name a folder in it, or leave something out with --exclude",
                    size(MOST_BYTES)
                )],
                commands: Vec::new(),
            });
            return Some(1);
        }
        if found.flawed.is_empty() {
            return None;
        }
        let why = found
            .flawed
            .iter()
            .map(|(sub, why)| format!("~/{}/{} {why}", self.rel, ui::flat(sub)))
            .chain(["nothing was added; the command below leaves out what is named here".into()]);
        let out: Vec<String> = found
            .flawed
            .iter()
            .map(|(sub, _)| pattern_for(sub))
            .collect();
        ui::failure(&ui::Failure {
            what: format!("~/{} was not added", self.rel),
            why: why.collect(),
            commands: vec![self.command(&out)],
        });
        Some(1)
    }

    fn mode(&self, f: &Found) -> Option<String> {
        let moved = edit::moved_mode(self.ctx, &self.layer(), &f.rel);
        let moved = moved.filter(|_| self.to.is_some());
        moved.or_else(|| edit::private_mode(self.ctx, &f.abs, &f.rel, None))
    }

    fn about(&self, f: &Found) -> String {
        let runs = self.ctx.sys.mode_of(&f.abs).unwrap_or(0) & 0o111 != 0;
        let mode = self.mode(f).map(|m| format!("mode {m}"));
        let mode = mode.or(runs.then(|| "executable".to_string()));
        let link = f.linked.as_ref().map(|to| format!("behind a link to {to}"));
        let notes: Vec<String> = mode.into_iter().chain(link).collect();
        notes.join(", ")
    }

    fn show(&self, found: &Collected) {
        let most = if ui::ui().wide { usize::MAX } else { SHOWN };
        let mut table = ui::Table::new(&["file", "size", "notes"]).align(1, ui::Align::Right);
        for f in found.fresh.iter().take(most) {
            table.row(vec![
                ui::flat(&f.sub),
                size(f.data.len() as u64),
                self.about(f),
            ]);
        }
        ui::table(&table);
        let more = found.fresh.len().saturating_sub(most);
        if more > 0 {
            ui::note(&format!("and {more} more; --wide shows all of them"));
        }
    }

    fn tell(&self, found: &Collected) {
        if !(found.fresh.is_empty() || found.skipped.is_empty() && found.differ.is_empty()) {
            ui::blank();
        }
        for (why, names) in &found.skipped {
            ui::left_out_note(&format!("left out: {} ({why})", some_of(names)));
        }
        if found.same > 0 {
            let is = if found.same == 1 { "is" } else { "are" };
            let files = n(found.same, "file", "files");
            ui::note(&format!("{files} {is} managed already"));
        }
        if found.differ.is_empty() {
            return;
        }
        ui::left_out_note(&format!(
            "managed already with other contents, and heimr leaves the copies as they are: {}",
            some_of(&found.differ)
        ));
        let command = format!("heimr diff files {}", self.home());
        ui::hint(&command, "shows the difference");
    }

    fn write(&self, state: &mut State, fresh: &[Found]) -> Result<()> {
        let mut written = Vec::new();
        let saved = self.copy_all(fresh, &mut written);
        if saved.is_err() {
            for path in &written {
                let _ = self.ctx.sys.remove(path);
            }
        }
        saved.with_context(|| format!("~/{} was not added", self.rel))?;
        for f in fresh {
            self.remember(state, f);
        }
        state.save(self.ctx.sys)
    }

    fn copy_all<'f>(&self, fresh: &'f [Found], written: &mut Vec<&'f Path>) -> Result<()> {
        let ctx = self.ctx;
        let mut doc = ctx.load_doc()?;
        for f in fresh {
            let exec = files::exec_mode(ctx, &f.abs, &f.target.path);
            ctx.sys.write(&f.target.path, &f.data, exec)?;
            written.push(&f.target.path);
            if let Some(mode) = self.mode(f) {
                let options = FileOptions::default().mode(Some(&mode));
                edit::declare_file(&mut doc, &f.target.layer, &f.rel, options)?;
            }
        }
        ctx.save_doc(&doc)
    }

    fn remember(&self, state: &mut State, f: &Found) {
        let ctx = self.ctx;
        let decides = copies::deciding(ctx, &f.rel).is_some_and(|c| c.layer == f.target.layer);
        if !decides || ctx.rank(&f.target.layer).is_none() {
            return;
        }
        let sha = files::sha256(&f.data);
        let mode = self.mode(f).or(ctx.desired.files_mode.get(&f.rel).cloned());
        let runs = ctx.sys.mode_of(&f.target.path).unwrap_or(0) & 0o111 != 0;
        let value = match mode.as_deref().and_then(files::parse_mode) {
            Some(want) => files::with_mode(sha, ctx.sys.mode_of(&f.abs).or(Some(want))),
            None if runs => Val::Hash(format!("{sha} +x")),
            None => Val::Hash(sha),
        };
        let key = EntryId::File(f.rel.clone()).key();
        state.set(&key, value.canon());
        state.mark_copied(&key, value.canon());
    }

    fn after(&self, found: &Collected) {
        let ctx = self.ctx;
        if ctx.rank(&self.layer()).is_none() {
            let label = self.layer().label();
            ui::note(&format!("this Mac does not use {label}"));
        } else if let Some(link) = copies::mac_link(ctx, self.rel) {
            edit::folder_link_note(ctx, &link, self.rel);
        } else if found.fresh.iter().any(|f| f.linked.is_some()) {
            let command = format!("heimr apply files {} --all", self.home());
            ui::hint(&command, "puts files where the links are");
        }
        saved(ctx, "sends it to the other Macs");
    }
}
