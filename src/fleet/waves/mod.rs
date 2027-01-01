use super::*;

mod book;
mod names;
mod send;

pub use book::{path, Book, Mac, Match, Terms, Turn, Way, APPLIED_NOTHING};
pub use names::{
    holds, note_taken_back, open_with, open_without, rename, take_out, undo_note, Undone,
};
pub(super) use send::guard;

pub struct Plan<'a> {
    pub first: &'a str,
    pub wave: Option<usize>,
    pub yes: bool,
    pub again: String,
}

#[derive(Default)]
pub struct Next {
    pub skip: Vec<String>,
    pub retry: bool,
    pub yes: bool,
    pub wait: Option<u64>,
    pub expires: Option<u64>,
    pub key: Option<String>,
    pub again: String,
}

const STATUS: &str = "heimr fleet rollout status";
const CONTINUE: &str = "heimr fleet rollout continue";
const STOP: &str = "heimr fleet rollout stop";

fn hold(ctx: &Ctx) -> Result<crate::system::Lock> {
    book::lock(ctx)?.ok_or_else(|| {
        anyhow::anyhow!("another heimr fleet rollout is at work here; try again when it is done")
    })
}

fn named_first(ctx: &Ctx, all: &[String], first: &str) -> Result<Vec<String>, String> {
    if !all.iter().any(|m| m == first) {
        if let Ok(count) = first.trim().parse::<usize>() {
            return match count {
                0 => Err("--first 0 leaves the first wave empty".into()),
                _ => Ok(all.iter().take(count).cloned().collect()),
            };
        }
    }
    let named = crate::select::resolve(&ctx.config, Some(first), None)?.unwrap_or_default();
    match named.iter().find(|m| !all.contains(m)) {
        Some(m) if *m == ctx.machine => Err(format!(
            "--first names {m}, which is this Mac; a rollout is for the others"
        )),
        Some(m) => Err(format!(
            "--first names {m}, which is not among the Macs of this rollout"
        )),
        None => Ok(named),
    }
}

pub fn divide(
    ctx: &Ctx,
    all: &[String],
    first: &str,
    wave: Option<usize>,
) -> Result<Vec<Vec<String>>, String> {
    let first = named_first(ctx, all, first)?;
    let rest: Vec<String> = all.iter().filter(|m| !first.contains(m)).cloned().collect();
    let size = wave.unwrap_or(rest.len()).max(1);
    let mut waves = vec![first];
    waves.extend(rest.chunks(size).map(<[String]>::to_vec));
    Ok(waves)
}

fn by(way: Way) -> &'static str {
    match way {
        Way::Repository => "by signed requests through the repository",
        Way::Direct => "by signed requests over SSH",
        Way::Ssh => "by running heimr apply over SSH",
    }
}

fn show_waves(ctx: &Ctx, book: &Book) {
    let mut table = ui::Table::new(&["wave", "machines"]);
    for (i, wave) in book.waves.iter().enumerate() {
        table.row(vec![(i + 1).to_string(), wave.join(", ")]);
    }
    ui::table(&table);
    ui::note(&format!(
        "every wave receives commit {}, {}",
        book.short(),
        by(book.terms.way)
    ));
    if !ctx.config.root.automation.auto_apply.is_empty() {
        ui::note("the agent on each Mac still applies the areas in [automation] auto_apply by itself, without waiting for its wave");
    }
}

fn agreed(ctx: &Ctx, (yes, again): (bool, &str), question: &str) -> Result<Option<i32>> {
    if yes {
        return Ok(None);
    }
    if !ctx.sys.person(ctx.interactive) {
        ui::failure(&ui::Failure {
            what: "Nothing sent".into(),
            why: vec![format!(
                "heimr asks before each wave, and {}; needs --yes.",
                ui::no_question()
            )],
            commands: vec![format!("{again} --yes")],
        });
        return Ok(Some(2));
    }
    ui::blank();
    let answer = ctx
        .sys
        .ask(&format!("{question} y yes, n no"), "no")?
        .unwrap_or_default();
    if ui::is_yes(&answer.to_lowercase()) {
        return Ok(None);
    }
    ui::done(Mark::Skip, "Nothing sent.");
    Ok(Some(2))
}

fn still_open(ctx: &Ctx, before: Option<&mut Book>) -> Result<bool> {
    let Some(book) = before.filter(|b| b.is_open()) else {
        return Ok(false);
    };
    book.refresh(ctx);
    book.save(ctx)?;
    if !book.is_open() {
        return Ok(false);
    }
    ui::failure(&ui::Failure {
        what: "No rollout started".into(),
        why: vec![format!(
            "the one of commit {} from {} is still open, at {}",
            book.short(),
            agent::local_time(book.started),
            book.place()
        )],
        commands: vec![STATUS.into(), STOP.into()],
    });
    Ok(true)
}

fn from_anywhere(ctx: &Ctx, key: &str) -> String {
    let path = agent::absolute(std::path::Path::new(key));
    let line = ["ssh-", "ecdsa-", "sk-"].iter().any(|s| key.starts_with(s));
    if key.starts_with('~') || (line && !ctx.sys.exists(&path)) {
        return key.to_string();
    }
    path.to_string_lossy().into_owned()
}

pub fn start(ctx: &Ctx, only: Option<&str>, plan: &Plan, mut terms: Terms) -> Result<i32> {
    terms.key = terms.key.as_deref().map(|key| from_anywhere(ctx, key));
    if let Some(code) = refuse_unknown(ctx, only) {
        return Ok(code);
    }
    let all = others(ctx, only);
    if all.is_empty() {
        ui::done(
            Mark::Skip,
            "No other machine to ask; heimr apply runs on this Mac.",
        );
        return Ok(0);
    }
    let waves = divide(ctx, &all, plan.first, plan.wave).map_err(ui::wrong_use)?;
    let _lock = hold(ctx)?;
    let mut before = Book::load(ctx)?;
    if still_open(ctx, before.as_mut())? {
        return Ok(1);
    }
    let commit = remote::pushed_head(ctx, &remote::remote_name(ctx))?;
    let mut book = Book::new(commit, waves, terms);
    show_waves(ctx, &book);
    if here_wanted(ctx, only) {
        ui::note("this Mac is in no wave; heimr apply runs here");
    }
    let question = format!("Start with {}?", book.wave().join(", "));
    if let Some(code) = agreed(ctx, (plan.yes, &plan.again), &question)? {
        return Ok(code);
    }
    let wave = book.wave().to_vec();
    let sent = send::send(ctx, &mut book, &wave);
    let nobody = book.macs.values().all(|mac| mac.turn == Turn::NoRequest);
    if sent.is_err() || nobody {
        put_back(ctx, before.as_ref())?;
        sent?;
        ui::done(
            Mark::Warn,
            "No Mac of the first wave received a request, so no rollout is open.",
        );
        return Ok(1);
    }
    book.save(ctx)?;
    Ok(conclude(&book))
}

fn put_back(ctx: &Ctx, before: Option<&Book>) -> Result<()> {
    match before {
        Some(book) => book.save(ctx),
        None => ctx.sys.remove(&path(ctx)).map(|_| ()),
    }
}

fn next_hint(book: &Book) {
    match book.next_wave() {
        Some(at) => ui::hint(CONTINUE, &format!("asks {}", book.waves[at].join(", "))),
        None => ui::hint(STATUS, "shows how far it is"),
    }
}

fn finished(book: &Book) -> i32 {
    let count = |turn: Turn| book.macs.values().filter(|m| m.turn == turn).count();
    let (done, skipped) = (count(Turn::Done), count(Turn::Skipped));
    let mut text = format!(
        "The rollout of commit {} is finished: {} reported success",
        book.short(),
        machines(done)
    );
    if skipped > 0 {
        text.push_str(&format!(", {skipped} skipped"));
    }
    let mark = if skipped > 0 { Mark::Warn } else { Mark::Ok };
    ui::done(mark, &format!("{text}."));
    0
}

fn conclude(book: &Book) -> i32 {
    let now = agent::now();
    let waiting = book.waiting_for();
    if waiting.is_empty() {
        if book.is_last() {
            return finished(book);
        }
        if book.wave().is_empty() {
            ui::done(Mark::Skip, &format!("No Mac is left in {}.", book.place()));
            next_hint(book);
            return 0;
        }
        let skipped = |m: &&String| book.macs[*m].turn == Turn::Skipped;
        let without = match book.wave().iter().filter(skipped).count() {
            0 => String::new(),
            count => format!(", {count} skipped"),
        };
        let place = book.place().replacen('w', "W", 1);
        ui::done(Mark::Ok, &format!("{place} was completed{without}."));
        next_hint(book);
        return 0;
    }
    let all_wait = waiting.iter().all(|m| book.macs[m].is_awaited(now));
    if book.terms.wait == 0 && all_wait {
        ui::done(Mark::Ok, "Request sent.");
        ui::hint(STATUS, "shows the answers once they arrive");
        return 0;
    }
    blocked(book, &waiting);
    1
}

fn name_them(book: &Book, waiting: &[String]) {
    let now = agent::now();
    for m in waiting {
        let mac = &book.macs[m];
        let mark = if mac.turn == Turn::Asked {
            Mark::Warn
        } else {
            Mark::Fail
        };
        ui::mark(mark, &format!("{m}  {}", mac.text(now)));
    }
}

fn taken_back(book: &Book, waiting: &[String]) -> Option<String> {
    let back: Vec<&str> = waiting
        .iter()
        .filter(|m| book.took_back(m))
        .map(String::as_str)
        .collect();
    let unsure = back.iter().any(|m| book.macs[*m].unsure);
    (!back.is_empty()).then(|| {
        format!(
            "{} {} commit {}, so the rollout remains at {}.",
            back.join(", "),
            if unsure {
                "may have reverted"
            } else {
                "reverted"
            },
            book.short(),
            book.place()
        )
    })
}

fn blocked(book: &Book, waiting: &[String]) {
    let skip = format!("{CONTINUE} --skip {}", shell_quote(&waiting.join(",")));
    if let Some(text) = taken_back(book, waiting) {
        ui::done(Mark::Warn, &text);
        return ui::hints(&[
            (
                STOP.to_string(),
                "ends it, so that another commit can go out".to_string(),
            ),
            (skip, "continues without them".to_string()),
        ]);
    }
    ui::done(
        Mark::Warn,
        &format!(
            "{} of {} in {} did not report success, so the rollout remains there.",
            waiting.len(),
            machines(book.wave().len()),
            book.place()
        ),
    );
    ui::hints(&[
        (format!("{CONTINUE} --retry"), "asks them again".to_string()),
        (skip, "continues without them".to_string()),
        (STOP.to_string(), "ends it".to_string()),
    ]);
}

fn moved_on(ctx: &Ctx, book: &Book) -> Result<bool> {
    let now = remote::upstream_commit(ctx, &remote::remote_name(ctx))?.1;
    if now == book.commit {
        return Ok(false);
    }
    let there: String = now.chars().take(7).collect();
    ui::failure(&ui::Failure {
        what: "Nothing sent".into(),
        why: vec![format!(
            "the repository is at commit {there} now, and this rollout is for {}; a Mac applies only the commit its repository is at, so the next wave would not receive what the first one received",
            book.short()
        )],
        commands: vec![STOP.into(), "heimr fleet rollout start --first 1".into()],
    });
    Ok(true)
}

fn skip(book: &mut Book, names: &[String]) -> Result<()> {
    for m in names {
        if !book.wave().contains(m) && !book.took_back(m) {
            return Err(ui::wrong_use(match book.wave() {
                [] => format!("--skip {m}: no Mac is left in {}", book.place()),
                wave => format!("--skip {m}: {} has {}", book.place(), wave.join(", ")),
            }));
        }
        let now = agent::now();
        let Some(mac) = book.macs.get_mut(m).filter(|mac| !mac.passed()) else {
            if book.macs[m].turn == Turn::Done {
                ui::note(&format!(
                    "{m} reported success, so there is nothing to skip"
                ));
            }
            continue;
        };
        if mac.may_still_run(now) && book.terms.way == Way::Repository {
            ui::note(&format!(
                "{m} may still apply when it wakes, because its request remains valid until {}",
                agent::local_time(mac.expires)
            ));
        }
        mac.said = mac.text(now);
        mac.turn = Turn::Skipped;
    }
    Ok(())
}

fn adjust(ctx: &Ctx, book: &mut Book, next: &Next) -> Result<()> {
    let shaped = next.wait.is_some() || next.expires.is_some() || next.key.is_some();
    if shaped && book.terms.way == Way::Ssh {
        return Err(ui::wrong_use(
            "--wait, --key and --expires shape a request, and this rollout runs heimr apply over SSH",
        ));
    }
    if book.terms.way == Way::Direct && next.expires.is_some() {
        return Err(ui::wrong_use(
            "--expires does nothing in this rollout, because a direct request ends with the connection",
        ));
    }
    if book.terms.way == Way::Direct && next.wait == Some(0) {
        return Err(ui::wrong_use(
            "--wait 0 does not go with a rollout over --direct, because the answer comes over the same connection",
        ));
    }
    book.terms.wait = next.wait.unwrap_or(book.terms.wait);
    book.terms.expires = next.expires.unwrap_or(book.terms.expires);
    if let Some(key) = &next.key {
        book.terms.key = Some(from_anywhere(ctx, key));
    }
    Ok(())
}

pub fn go_on(ctx: &Ctx, next: &Next) -> Result<i32> {
    let _lock = hold(ctx)?;
    let Some(mut book) = Book::load(ctx)?.filter(|b| b.stopped.is_none()) else {
        ui::failure(&ui::Failure {
            what: "Nothing sent".into(),
            why: vec!["no rollout is open here".into()],
            commands: vec!["heimr fleet rollout start --first 1".into()],
        });
        return Ok(1);
    };
    if book.is_open() {
        book.refresh(ctx);
        book.save(ctx)?;
    }
    if !book.is_open() {
        return Ok(finished(&book));
    }
    adjust(ctx, &mut book, next)?;
    skip(&mut book, &next.skip)?;
    let waiting = book.waiting_for();
    let to = if waiting.is_empty() {
        let Some(at) = book.next_wave() else {
            book.save(ctx)?;
            return Ok(finished(&book));
        };
        book.current = at;
        book.wave().to_vec()
    } else if next.retry {
        let again = waiting.iter().filter(|m| !book.took_back(m));
        again.cloned().collect()
    } else {
        Vec::new()
    };
    if to.is_empty() {
        book.save(ctx)?;
        name_them(&book, &waiting);
        blocked(&book, &waiting);
        return Ok(1);
    }
    go_to(ctx, book, &to, next)
}

fn go_to(ctx: &Ctx, mut book: Book, to: &[String], next: &Next) -> Result<i32> {
    if moved_on(ctx, &book)? {
        return Ok(1);
    }
    ui::note(&format!(
        "{} receives commit {}, {}",
        book.place(),
        book.short(),
        by(book.terms.way)
    ));
    let question = format!("Continue with {}?", to.join(", "));
    let again = format!("{CONTINUE}{}", next.again);
    if let Some(code) = agreed(ctx, (next.yes, &again), &question)? {
        return Ok(code);
    }
    let before = Book::load(ctx)?;
    if let Err(e) = send::send(ctx, &mut book, to) {
        put_back(ctx, before.as_ref())?;
        return Err(e);
    }
    book.save(ctx)?;
    Ok(conclude(&book))
}

fn show(book: &Book) {
    let now = agent::now();
    let mut table = ui::Table::new(&["wave", "machine", "state"]);
    for (i, wave) in book.waves.iter().enumerate() {
        for m in wave {
            let state = book
                .macs
                .get(m)
                .map_or_else(|| "not asked yet".into(), |mac| mac.text(now));
            table.row(vec![(i + 1).to_string(), m.clone(), state]);
        }
    }
    ui::table(&table);
    ui::note(&format!(
        "commit {}, started {}, {}",
        book.short(),
        agent::local_time(book.started),
        by(book.terms.way)
    ));
}

pub fn status(ctx: &Ctx) -> Result<i32> {
    let lock = book::lock(ctx)?;
    let Some(mut book) = Book::load(ctx)? else {
        ui::done(Mark::Skip, "No rollout has been started here.");
        return Ok(0);
    };
    if lock.is_none() {
        show(&book);
        ui::done(Mark::Step, "Another heimr fleet rollout is at work here.");
        return Ok(0);
    }
    book.refresh(ctx);
    book.save(ctx)?;
    show(&book);
    if let Some(at) = book.stopped {
        let text = format!("The rollout was stopped {}.", agent::local_time(at));
        ui::done(Mark::Skip, &text);
        return Ok(0);
    }
    let waiting = book.waiting_for();
    if waiting.is_empty() {
        return Ok(conclude(&book));
    }
    let now = agent::now();
    let stuck = waiting
        .iter()
        .filter(|m| !book.macs[*m].is_awaited(now))
        .count();
    if stuck == 0 {
        let text = format!(
            "Waiting for {} in {}.",
            machines(waiting.len()),
            book.place()
        );
        ui::done(Mark::Step, &text);
        return Ok(0);
    }
    let text = taken_back(&book, &waiting).unwrap_or_else(|| {
        format!(
            "{} in {} did not report success.",
            machines(stuck),
            book.place()
        )
    });
    ui::done(Mark::Warn, &text);
    ui::hint(CONTINUE, "shows how to continue");
    Ok(1)
}

pub fn stop(ctx: &Ctx) -> Result<i32> {
    let _lock = hold(ctx)?;
    let Some(mut book) = Book::load(ctx)?.filter(Book::is_open) else {
        ui::done(Mark::Skip, "No rollout is open here.");
        return Ok(0);
    };
    book.refresh(ctx);
    if !book.is_open() {
        book.save(ctx)?;
        return Ok(finished(&book));
    }
    book.stopped = Some(agent::now());
    book.save(ctx)?;
    show(&book);
    let now = agent::now();
    let open = |m: &&String| book.macs[*m].may_still_run(now);
    let still: Vec<&str> = book.macs.keys().filter(open).map(String::as_str).collect();
    if !still.is_empty() && book.terms.way == Way::Repository {
        ui::note(&format!(
            "stopping withdraws no request, so {} may still apply this commit",
            still.join(", ")
        ));
    }
    ui::done(Mark::Ok, "The rollout is stopped; no more waves start.");
    if book.macs.values().any(|m| m.turn == Turn::Done) {
        ui::hint(
            "heimr fleet undo",
            "reverts the last apply on the Macs given with --machines",
        );
    }
    Ok(0)
}
