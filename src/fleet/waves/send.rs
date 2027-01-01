use super::book::{applied_before, in_an_earlier_run, nothing_applied};
use super::*;
use std::cell::RefCell;

const OTHER_COMMIT: i32 = 93;
const UNCOMMITTED: i32 = 94;

fn rights_first(m: &str) -> String {
    let apply = format!(
        "heimr fleet apply --machines {} --ssh --sudo each --yes",
        shell_quote(m)
    );
    format!(
        "some changes there need administrator rights; {} gives them, and then --retry continues",
        ui::with_prefix(&apply)
    )
}

pub fn send(ctx: &Ctx, book: &mut Book, to: &[String]) -> Result<()> {
    let before = book.macs.clone();
    for m in to {
        book.macs.insert(m.clone(), Mac::with(Turn::Asked, ""));
    }
    book.save(ctx)?;
    let ran = match book.terms.way {
        Way::Repository => through_repository(ctx, book, (to, &before)),
        Way::Direct => directly(ctx, book, to),
        Way::Ssh => over_ssh(ctx, book, (to, &before)),
    };
    if ran.is_err() {
        book.macs = before;
    }
    ran
}

fn request(book: &Book) -> Ask {
    let Terms {
        areas,
        new,
        expires,
        key,
        ..
    } = book.terms.clone();
    Ask {
        command: "apply",
        at: Some(book.commit.clone()),
        new,
        areas,
        no_quit: false,
        runs: BTreeMap::new(),
        expires,
        key,
    }
}

fn through_repository(
    ctx: &Ctx,
    book: &mut Book,
    (to, before): (&[String], &BTreeMap<String, Mac>),
) -> Result<()> {
    let mut checked = Checked::default();
    let free = without_stopped(ctx, to.to_vec(), "apply", &mut checked);
    for m in to.iter().filter(|m| !free.contains(m)) {
        let why = "remote control is off there, or no report came under that name yet";
        book.macs.insert(m.clone(), Mac::with(Turn::NoRequest, why));
    }
    if free.is_empty() {
        return Ok(());
    }
    let sent = remote::send_after(ctx, &free, &request(book), &mut checked)?;
    let asked = without_held(free, &sent, "apply");
    for (m, waiting) in &sent.held {
        let earlier = before.get(m).filter(|mac| mac.turn == Turn::Asked);
        let why = format!("its {waiting} request from before still waits");
        let mac = earlier.cloned();
        book.macs.insert(
            m.clone(),
            mac.unwrap_or_else(|| Mac::with(Turn::NoRequest, why)),
        );
    }
    if asked.is_empty() {
        return Ok(());
    }
    for m in &asked {
        book.macs.insert(m.clone(), Mac::asked(m, &sent));
    }
    if let Err(e) = book.save(ctx) {
        ui::warn(&format!(
            "the request is sent, and heimr could not note that down: {e:#}"
        ));
    }
    if let Some(why) = &sent.doubt {
        ui::warn(&format!(
            "heimr cannot determine whether the request reached {}: {}; {}",
            asked.join(", "),
            why.broke,
            why.after
        ));
        return Ok(());
    }
    ui::mark(
        Mark::Step,
        &format!(
            "Asked {} for apply; the request remains valid until {}.",
            asked.join(", "),
            agent::local_time(sent.req.expires)
        ),
    );
    if book.terms.wait > 0 {
        await_answers(ctx, book, (&asked, &sent), &mut checked);
    }
    Ok(())
}

fn await_answers(
    ctx: &Ctx,
    book: &mut Book,
    (asked, sent): (&[String], &Sent),
    checked: &mut Checked,
) {
    let wait = book.terms.wait;
    let look = match remote::wait_after(ctx, asked, sent, wait, checked) {
        Ok(look) => look,
        Err(e) => {
            return ui::warn(&format!(
                "the request is sent, and no answer could be read: {e:#}"
            ))
        }
    };
    let gone = replaced_unread(ctx, asked, &look, sent);
    let tally = answer_marks(&Replies {
        machines: asked,
        look: &look,
        sent: std::slice::from_ref(sent),
        gone: &gone,
        wait,
        left_out: 0,
        direct: false,
    });
    if tally.silent > 0 {
        asleep_note(&sent.req);
    }
    for m in asked {
        book.take(m, &look, (sent, &gone));
    }
    name_idle(book, asked);
}

fn name_idle(book: &Book, macs: &[String]) {
    for m in macs {
        let mac = book.macs.get(m).filter(|mac| mac.turn == Turn::Failed);
        if let Some(mac) = mac.filter(|mac| mac.said.starts_with(APPLIED_NOTHING)) {
            ui::mark(Mark::Fail, &format!("{m}  {}", mac.said));
        }
    }
}

fn idle_there(answer: &Output) -> Option<String> {
    let said = answer.stdout_str();
    let line = said.lines().map(remote_mark);
    let left = line
        .filter_map(|l| l.strip_prefix("Nothing to apply; ")?.strip_suffix('.'))
        .rfind(|left| left.contains(" not readable"))?;
    let reasons = commands::REASONS_ABOVE.iter();
    let left = reasons.fold(left, |left, end| left.strip_suffix(end).unwrap_or(left));
    Some(format!(
        "{APPLIED_NOTHING}{}; heimr status on that Mac shows the reason",
        ui::foreign(left, FOREIGN_LINE)
    ))
}

fn directly(ctx: &Ctx, book: &mut Book, to: &[String]) -> Result<()> {
    let how = direct::How {
        wait: book.terms.wait,
        rollout: Rollout {
            parallel: book.terms.parallel,
            ..Default::default()
        },
        again: String::new(),
    };
    let names = to.join(",");
    let got = direct::asked(ctx, Some(&names), &mut request(book), &how)?;
    let Ok(got) = got else {
        for m in to {
            let why = "this Mac has no key or no address for a direct request";
            book.macs.insert(m.clone(), Mac::with(Turn::NoRequest, why));
        }
        return Ok(());
    };
    let look = got.look();
    let replies = Replies {
        machines: &got.machines,
        look: &look,
        sent: &got.sent,
        gone: &remote::Instead::new(),
        wait: how.wait,
        left_out: 0,
        direct: true,
    };
    answer_marks(&replies);
    for m in to {
        if let Some(why) = got.never_ran(m) {
            let why = ui::as_typed(why, "heimr fleet");
            book.macs.insert(m.clone(), Mac::with(Turn::Failed, why));
        } else if got.machines.contains(m) {
            book.take(m, &look, (replies.sent_to(m), replies.gone));
        } else {
            let why = "its [machine] section has no usable ssh address";
            book.macs.insert(m.clone(), Mac::with(Turn::NoRequest, why));
        }
    }
    name_idle(book, to);
    Ok(())
}

pub fn guard(at: &str) -> String {
    format!(
        "at=$(git -C \"$repo\" rev-parse HEAD 2>/dev/null); [ \"$at\" = {} ] || {{ echo \"$at\"; exit {OTHER_COMMIT}; }}; if git -C \"$repo\" status --porcelain | grep -v \"[.]DS_Store$\" | grep -q .; then exit {UNCOMMITTED}; fi; ",
        shell_quote(at)
    )
}

fn why_not(book: &Book, answer: &Output) -> Option<String> {
    match answer.code {
        OTHER_COMMIT => {
            let said = answer.stdout_str();
            let there = Some(said.trim()).filter(|t| remote::full_commit(t));
            Some(format!(
                "its repository is at {}, and this rollout is for {}, so nothing was applied",
                there.map_or("no commit heimr can read", |t| &t[..7]),
                book.short()
            ))
        }
        UNCOMMITTED => {
            Some("its repository has uncommitted changes, so nothing was applied".into())
        }
        _ => None,
    }
}

fn why_failed(job: &Job, answer: &Output) -> Option<String> {
    if answer.code == 255 {
        return Some(unreachable_why(&job.target, &answer.stderr));
    }
    let rights = missing_rights(&Root::Plain, answer).map(|why| match why.contains("--sudo") {
        true => rights_first(&job.machine),
        false => why.to_string(),
    });
    left_undone(rights, answer)
}

#[derive(Default)]
struct Heard {
    why: Option<String>,
    before: Option<String>,
    run: Option<Option<u64>>,
    earlier: Vec<u64>,
    left: usize,
    differ: Option<String>,
}

fn differ_there(answer: &Output) -> Option<String> {
    let said = answer.stdout_str();
    let labels = said.lines().map(str::trim);
    let labels = labels.filter_map(journal::read_still_differs);
    let labels: Vec<String> = labels.map(|l| ui::foreign(l, FOREIGN_LINE)).collect();
    (!labels.is_empty()).then(|| format!("failed: {}", commands::still_differ(&labels)))
}

fn told_there(answer: &Output) -> Answer {
    let said = answer.stdout_str();
    let lines = || said.lines().map(str::trim);
    let taken = lines().filter_map(journal::read_left_as_it_was);
    Answer {
        earlier: lines()
            .filter_map(journal::read_applied_before)
            .take(journal::UNDOS_KEPT)
            .collect(),
        left: taken
            .map(|label| remote::taken_back_there(&ui::foreign(label, FOREIGN_LINE)))
            .collect(),
        ..Default::default()
    }
}

fn heard(book: &Book, answer: &Output, went: Remote) -> Heard {
    let there = told_there(answer);
    let count = applied_before(&there);
    let run = run_named(answer);
    let idle = idle_there(answer).filter(|_| went == Remote::Done);
    let stands = count > 0 && run == Some(None);
    let rest = match (&idle, went) {
        (Some(left), _) => left.replacen(APPLIED_NOTHING, ", ", 1),
        (None, Remote::Skipped) => ", and other entries wait for a decision at that Mac".into(),
        _ => String::new(),
    };
    Heard {
        why: why_not(book, answer)
            .or_else(|| nothing_applied(&there, &book.terms.areas))
            .or_else(|| idle.filter(|_| !stands)),
        before: stands.then(|| in_an_earlier_run(count) + &rest),
        run,
        earlier: there.earlier.into_keys().collect(),
        left: left_there(answer),
        differ: differ_there(answer),
    }
}

fn left_there(answer: &Output) -> usize {
    let said = answer.stdout_str();
    let mut lines = said.lines().map(str::trim);
    lines.find_map(journal::read_left_there).unwrap_or(0)
}

fn show_there(book: &Book, job: &Job, answer: &Output, went: Remote) -> Heard {
    let m = &job.machine;
    let mut heard = heard(book, answer, went);
    if let Some(why) = &heard.why {
        if why.starts_with(APPLIED_NOTHING) {
            shown_lines(m, answer);
        }
        ui::mark(Mark::Fail, &format!("{m}  {why}"));
        return heard;
    }
    if let Some(said) = heard.before.as_ref().filter(|_| went != Remote::Failed) {
        let mark = match went {
            Remote::Skipped => Mark::Warn,
            _ => Mark::Ok,
        };
        shown_lines(m, answer);
        ui::mark(mark, &format!("{m}  {said}"));
        return heard;
    }
    heard.why = why_failed(job, answer).filter(|_| went == Remote::Failed);
    if let Some(why) = &heard.why {
        shown_lines(m, answer);
        failed_on(m, answer.code, Some(why));
    } else {
        apply_show(&Root::Plain, job, answer, went);
        heard.why = heard.differ.take().filter(|_| went == Remote::Failed);
    }
    if heard.left > 0 && went == Remote::Done && left_unread(answer).is_none() {
        let left = heard.left;
        ui::mark(
            Mark::Warn,
            &format!("{m}  {left} left there; heimr status on that Mac shows the reason"),
        );
    }
    heard
}

fn over_ssh(
    ctx: &Ctx,
    book: &mut Book,
    (to, before): (&[String], &BTreeMap<String, Mac>),
) -> Result<()> {
    let all = RefCell::new(BTreeMap::new());
    let show = |job: &Job, answer: &Output, remote: Remote| {
        let heard = show_there(book, job, answer, remote);
        all.borrow_mut().insert(job.machine.clone(), heard);
    };
    let sync =
        |here: &Here, job: &Job, stand: Option<Stand>| sync_there(ctx, here, job, stand).note();
    let step = Step {
        args: "apply --yes",
        at: Some(&book.commit),
        outcome: &apply_outcome,
        show: &show,
        before: Some(&sync),
        root: &Root::Plain,
    };
    let at_once = Rollout {
        parallel: book.terms.parallel,
        ..Default::default()
    };
    let reached = for_each_remote(ctx, Some(&to.join(",")), at_once, &step)?;
    let mut all = all.into_inner();
    for m in to {
        let heard = all.remove(m).unwrap_or_default();
        let mut mac = after_ssh(reached.went.get(m), &heard);
        if reached.cut.contains(m) {
            mac.said
                .push_str("; the connection broke there, so that Mac may or may not have applied");
        }
        let earlier = before.get(m);
        mac.run = heard.run.flatten().or(earlier.and_then(|mac| mac.run));
        mac.no_run = heard.run == Some(None) && earlier.is_none_or(|mac| mac.no_run);
        book.macs.insert(m.clone(), mac);
    }
    Ok(())
}

fn after_ssh(went: Option<&Remote>, heard: &Heard) -> Mac {
    let told = heard.why.as_deref();
    let failed = |usual: &str| Mac::with(Turn::Failed, told.unwrap_or(usual));
    let done = |said: &str| Mac {
        earlier: heard.earlier.clone(),
        ..Mac::with(Turn::Done, said)
    };
    match (went, told, heard.before.as_deref()) {
        (Some(Remote::Done | Remote::Skipped), None, Some(said)) => done(said),
        (Some(Remote::Done | Remote::Current), None, None) => match heard.left {
            0 => done("applied"),
            left => done(&format!("applied, {left} left there")),
        },
        (Some(Remote::Skipped), ..) => failed(
            "nothing applied; entries there are new or in conflict and wait for a decision at that Mac",
        ),
        (Some(_), ..) => failed("heimr apply failed there"),
        (None, ..) => Mac::with(
            Turn::NoRequest,
            "its [machine] section has no usable ssh address",
        ),
    }
}
