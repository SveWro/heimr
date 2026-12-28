use super::*;

impl Book {
    fn wave_of(&self, m: &str) -> Option<usize> {
        self.waves.iter().position(|w| w.iter().any(|n| n == m))
    }
}

pub fn holds(ctx: &Ctx, m: &str) -> Result<Option<String>> {
    let Some(book) = Book::load(ctx)? else {
        return Ok(None);
    };
    Ok(book.wave_of(m).map(|at| {
        format!(
            "wave {} of {} in the rollout of commit {}",
            at + 1,
            book.waves.len(),
            book.short()
        )
    }))
}

pub fn open_with(ctx: &Ctx, m: &str) -> Result<Option<String>> {
    let open = Book::load(ctx)?.filter(Book::is_open);
    Ok(open
        .filter(|book| book.wave_of(m).is_some())
        .map(|book| book.short().to_string()))
}

fn without(book: &mut Book, gone: &[&str]) {
    for wave in &mut book.waves {
        wave.retain(|n| !gone.contains(&n.as_str()));
    }
    book.macs.retain(|n, _| !gone.contains(&n.as_str()));
}

pub fn open_without(ctx: &Ctx, gone: &[&str]) -> Option<String> {
    let mut book = Book::load(ctx).ok()??;
    gone.iter().find(|m| book.wave_of(m).is_some())?;
    without(&mut book, gone);
    book.is_open().then(|| book.short().to_string())
}

pub fn take_out(ctx: &Ctx, m: &str) -> Result<()> {
    let _lock = hold(ctx)?;
    let Some(mut book) = Book::load(ctx)? else {
        return Ok(());
    };
    without(&mut book, &[m]);
    if book.waves.iter().all(Vec::is_empty) {
        return ctx.sys.remove(&path(ctx)).map(|_| ());
    }
    book.save(ctx)
}

pub fn rename(ctx: &Ctx, old: &str, new: &str) -> Result<()> {
    let _lock = hold(ctx)?;
    let Some(mut book) = Book::load(ctx)? else {
        return Ok(());
    };
    for name in book.waves.iter_mut().flatten().filter(|n| *n == old) {
        *name = new.to_string();
    }
    if let Some(mac) = book.macs.remove(old) {
        book.macs.insert(new.to_string(), mac);
    }
    book.save(ctx)
}

pub struct Undone<'a> {
    pub machine: &'a str,
    pub run: Option<u64>,
    pub unsure: bool,
}

fn held_up(book: &Book, macs: &[&str]) -> Option<String> {
    (!macs.is_empty()).then(|| {
        format!(
            "{} applied commit {} in the open rollout, which goes no further once that is taken back; {} ends it",
            macs.join(", "),
            book.short(),
            ui::with_prefix(STOP)
        )
    })
}

pub fn undo_note<'a>(
    ctx: &Ctx,
    runs: impl Iterator<Item = (&'a str, Option<u64>)>,
) -> Option<String> {
    let book = Book::load(ctx).ok().flatten().filter(Book::is_open)?;
    let its = runs.filter(|(m, run)| book.is_its_run(m, *run) != Match::No);
    held_up(&book, &its.map(|(m, _)| m).collect::<Vec<_>>())
}

pub fn note_taken_back(ctx: &Ctx, undone: &[Undone]) -> Result<Option<String>> {
    if undone.is_empty() || Book::load(ctx)?.filter(Book::is_open).is_none() {
        return Ok(None);
    }
    let _lock = hold(ctx)?;
    let Some(mut book) = Book::load(ctx)?.filter(Book::is_open) else {
        return Ok(None);
    };
    let mut its = Vec::new();
    for one in undone {
        let found = book.is_its_run(one.machine, one.run);
        if found == Match::No {
            continue;
        }
        book.note_taken_back(one.machine, one.unsure || found == Match::Maybe);
        its.push(one.machine);
    }
    book.save(ctx)?;
    Ok(held_up(&book, &its))
}
