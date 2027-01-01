use super::*;
use crate::background;
use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

pub const MAX_MESSAGE: usize = 512 * 1024;
pub const HEAR_SECS: u64 = 10;
const TAKE_SECS: u64 = 600;
const RUN_SECS: u64 = 3600;
const STEP_MS: u64 = 500;
const BEAT: u64 = 10;
const DOOR_TRIES: u32 = 8;
const DOOR_PAUSE_MS: u64 = 250;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    heimr: u32,
    request: String,
    signature: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Wire {
    heimr: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refused: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    taken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    report: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Report { report: String, signature: String },
    Refused(String),
    Unanswered(String),
}

const START: &[u8] = b"{\"heimr\":";

impl Reply {
    fn plain() -> Reply {
        Reply::Refused(String::new())
    }

    pub fn to_text(&self) -> String {
        let wire = match self {
            Reply::Report { report, signature } => Wire {
                heimr: FORMAT,
                report: Some(report.clone()),
                signature: Some(signature.clone()),
                ..Default::default()
            },
            Reply::Refused(why) => Wire {
                heimr: FORMAT,
                refused: Some(why.clone()),
                ..Default::default()
            },
            Reply::Unanswered(why) => Wire {
                heimr: FORMAT,
                refused: Some(why.clone()),
                taken: true,
                ..Default::default()
            },
        };
        format!("{}\n", serde_json::to_string(&wire).unwrap_or_default())
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Reply> {
        bytes.rsplit(|b| *b == b'\n').find_map(Reply::from_line)
    }

    fn from_line(line: &[u8]) -> Option<Reply> {
        let at = line.windows(START.len()).position(|w| w == START)?;
        let wire: Wire = serde_json::from_slice(&line[at..]).ok()?;
        if wire.heimr != FORMAT {
            let why = format!(
                "it answers in format {}, and the heimr here reads format {FORMAT}; update both",
                wire.heimr
            );
            return Some(if wire.taken || wire.refused.is_none() {
                Reply::Unanswered(why)
            } else {
                Reply::Refused(why)
            });
        }
        match (wire.refused, wire.report, wire.signature) {
            (Some(why), ..) if wire.taken => Some(Reply::Unanswered(why)),
            (Some(why), ..) => Some(Reply::Refused(why)),
            (None, Some(report), Some(signature)) => Some(Reply::Report { report, signature }),
            _ => None,
        }
    }
}

pub struct Caller<'a> {
    pub hear: &'a mut dyn FnMut() -> Option<Vec<u8>>,
    pub say: &'a mut dyn FnMut(&str) -> bool,
}

pub fn hear(from: impl Read + Send + 'static, max: usize, secs: u64) -> Option<Vec<u8>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut heard = Vec::new();
        let read = from.take(max as u64 + 1).read_to_end(&mut heard);
        let _ = tx.send(read.ok().map(|_| heard));
    });
    let heard = rx.recv_timeout(Duration::from_secs(secs)).ok().flatten()?;
    (heard.len() <= max).then_some(heard)
}

fn inbox(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "direct-request")
}

fn outbox(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "direct-answer")
}

fn run_lock(ctx: &Ctx) -> PathBuf {
    inbox(ctx).with_extension("lock")
}

fn door_lock(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "direct-door").with_extension("lock")
}

#[derive(Serialize, Deserialize)]
struct Waiting {
    received: u64,
    request: String,
    signature: String,
}

#[derive(Serialize, Deserialize)]
struct Left {
    digest: String,
    report: String,
    signature: String,
}

fn stored(ctx: &Ctx) -> Option<Waiting> {
    let bytes = ctx.sys.read(&inbox(ctx)).ok().flatten()?;
    let waiting = serde_json::from_slice::<Waiting>(&bytes).ok();
    let now = agent::now();
    let fresh = waiting.filter(|w| w.received > now || agent::within(w.received, now, TAKE_SECS));
    if fresh.is_none() {
        let _ = take_out(ctx);
    }
    fresh
}

pub fn waits(ctx: &Ctx) -> bool {
    stored(ctx).is_some()
}

pub(super) fn waiting(ctx: &Ctx, started: u64) -> Option<Delivery> {
    let found = stored(ctx)?;
    let arrived_later = found.received > started && found.received <= agent::now();
    (!arrived_later).then(|| Delivery {
        way: Way::Direct,
        payload: found.request.into_bytes(),
        signature: found.signature.into_bytes(),
    })
}

pub(super) fn take_out(ctx: &Ctx) -> Result<()> {
    ctx.sys.remove(&inbox(ctx)).map(|_| ())
}

pub(super) fn leave(ctx: &Ctx, sent: &str, files: &[(String, Vec<u8>)]) -> Result<()> {
    let [(_, report), (_, signature)] = files else {
        bail!("the report has no signature");
    };
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let left = Left {
        digest: sent.to_string(),
        report: text(report),
        signature: text(signature),
    };
    write_atomic(ctx, &outbox(ctx), &serde_json::to_vec(&left)?)
}

pub fn clear(ctx: &Ctx) {
    for path in [inbox(ctx), outbox(ctx)] {
        let _ = ctx.sys.remove(&path);
    }
}

fn left_for(ctx: &Ctx, sent: &str) -> Option<Reply> {
    let bytes = ctx.sys.read(&outbox(ctx)).ok().flatten()?;
    let left: Left = serde_json::from_slice(&bytes).ok()?;
    (left.digest == sent).then_some(Reply::Report {
        report: left.report,
        signature: left.signature,
    })
}

pub fn serve(ctx: &Ctx, caller: &mut Caller) -> i32 {
    let reply = reply_to(ctx, caller);
    let answered = matches!(reply, Reply::Report { .. });
    let said = (caller.say)(&reply.to_text());
    i32::from(!(answered && said))
}

fn reply_to(ctx: &Ctx, caller: &mut Caller) -> Reply {
    let Some(door) = through_the_door(ctx) else {
        return Reply::plain();
    };
    let Some(delivery) = (caller.hear)().and_then(|heard| delivery(&heard)) else {
        return Reply::plain();
    };
    let sent = match admitted(ctx, &delivery) {
        Ok(sent) => sent,
        Err(why) => return Reply::Refused(why),
    };
    let Ok(Some(_run)) = ctx.sys.try_lock(&run_lock(ctx)) else {
        return Reply::Refused(
            "another direct request is running there; try again when it is done".into(),
        );
    };
    drop(door);
    let reply = hand_over(ctx, caller, &delivery, &sent).unwrap_or_else(|e| {
        Reply::Refused(format!(
            "the request could not be handed to the agent: {e:#}"
        ))
    });
    clear(ctx);
    reply
}

fn through_the_door(ctx: &Ctx) -> Option<crate::system::Lock> {
    for _ in 0..DOOR_TRIES {
        match ctx.sys.try_lock(&door_lock(ctx)) {
            Ok(Some(door)) => return Some(door),
            Ok(None) => ctx.sys.pause(DOOR_PAUSE_MS),
            Err(_) => return None,
        }
    }
    None
}

fn delivery(heard: &[u8]) -> Option<Delivery> {
    let message: Message = serde_json::from_slice(heard).ok()?;
    (message.heimr == FORMAT).then(|| Delivery {
        way: Way::Direct,
        payload: message.request.into_bytes(),
        signature: message.signature.into_bytes(),
    })
}

fn admitted(ctx: &Ctx, delivery: &Delivery) -> Result<String, String> {
    let nothing = String::new;
    let state = State::load(ctx.sys, &ctx.state_path);
    if state.is_ok_and(|state| crate::machines::no_right_to_speak(ctx, &state).is_some()) {
        return Err(nothing());
    }
    let grant = load_grant(ctx).ok().flatten().ok_or_else(nothing)?;
    let mode = granted(Some(&grant));
    if mode == Mode::Off {
        return Err(nothing());
    }
    let mut memo = load_memo(ctx);
    let before = memo.clone();
    let checked = check_request(ctx, (&grant, mode), &mut memo, delivery, &mut Vec::new());
    let incoming = checked.ok().flatten().ok_or_else(nothing)?;
    let sent = digest(&[&delivery.payload]);
    if let Incoming::Refused { signer, reason, .. } = incoming {
        if signer.is_empty() {
            return Err(nothing());
        }
        let counts = memo.seq != before.seq
            || memo.refused.contains_key(&sent) != before.refused.contains_key(&sent);
        if !counts {
            return Err(reason);
        }
    }
    match out_of_reach(ctx) {
        Some(why) => Err(why),
        None => Ok(sent),
    }
}

fn out_of_reach(ctx: &Ctx) -> Option<String> {
    let loaded = Ctx::load(
        ctx.sys,
        Some(ctx.repo.clone()),
        ctx.machine_explicit.then(|| ctx.machine.clone()),
        Some(ctx.state_path.clone()),
    );
    let Ok(here) = loaded else {
        return Some(format!(
            "{CONFIG_FILE} does not load there, so its agent takes no request; heimr check on that Mac shows the reason"
        ));
    };
    let grant = load_grant(&here).ok().flatten();
    if effective(&here, grant.as_ref()) == Mode::Off {
        return Some(format!(
            "remote = \"off\" under [automation] in {CONFIG_FILE} keeps every Mac from taking requests"
        ));
    }
    agent::unanswered(&here)
}

fn hand_over(ctx: &Ctx, caller: &mut Caller, delivery: &Delivery, sent: &str) -> Result<Reply> {
    clear(ctx);
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let waiting = Waiting {
        received: agent::now(),
        request: text(&delivery.payload),
        signature: text(&delivery.signature),
    };
    write_atomic(ctx, &inbox(ctx), &serde_json::to_vec(&waiting)?)?;
    if !wakes_the_agent(ctx) {
        return Ok(Reply::Refused(
            "its agent did not start, because no user is logged in there or macOS keeps the agent from running; heimr doctor --remote on that Mac shows which".into(),
        ));
    }
    Ok(answer_to(ctx, caller, sent))
}

fn wakes_the_agent(ctx: &Ctx) -> bool {
    let Ok(uid) = agent::uid(ctx) else {
        return false;
    };
    let target = format!("gui/{uid}/{}", agent::LABEL);
    let kicked = crate::launchd::change(ctx.sys, &["kickstart", &target]);
    kicked.is_ok_and(|o| o.ok()) || agent::loaded(ctx).unwrap_or(false) || background::runs(ctx)
}

fn answer_to(ctx: &Ctx, caller: &mut Caller, sent: &str) -> Reply {
    let mut steps = 0;
    loop {
        let untouched = ctx.sys.exists(&inbox(ctx));
        let ended = !untouched && run_is_over(ctx);
        if let Some(reply) = left_for(ctx, sent) {
            return reply;
        }
        if !matches!(load_grant(ctx), Ok(Some(_))) {
            return Reply::Unanswered(
                "remote control was switched off there in the meantime".into(),
            );
        }
        if ended && load_memo(ctx).waits_for(sent) {
            return Reply::Unanswered(WAITS_THERE.into());
        }
        if ended {
            return Reply::Unanswered("the run that took the request ended before it answered; heimr agent status on that Mac shows its last run".into());
        }
        let waited = steps * STEP_MS / 1000;
        if untouched && waited >= TAKE_SECS || waited >= RUN_SECS {
            return Reply::Unanswered(format!("its agent gave no answer within {}", span(waited)));
        }
        if steps % BEAT == 0 && !(caller.say)("\n") {
            return Reply::plain();
        }
        if untouched && steps > 0 && steps % BEAT == 0 {
            wakes_the_agent(ctx);
        }
        ctx.sys.pause(STEP_MS);
        steps += 1;
    }
}

fn run_is_over(ctx: &Ctx) -> bool {
    let lock = crate::state::lock_path(&ctx.state_path);
    matches!(ctx.sys.try_lock(&lock), Ok(Some(_)))
}

pub fn key_path(ctx: &Ctx) -> PathBuf {
    beside_state(ctx, "direct-key").with_extension("")
}

pub fn public_key(ctx: &Ctx) -> Result<String> {
    own_key(ctx, &key_path(ctx), "direct")
}

pub fn show_key(ctx: &Ctx) -> Result<i32> {
    let line = public_key(ctx)?;
    ui::line(&line);
    ui::blank();
    ui::note("this key opens nothing but heimr on a Mac that allows it, and requests still need the signature of the key heimr fleet key chose");
    ui::hint_there(
        &format!(
            "heimr remote direct on --key {}",
            crate::output::shell_quote(&line)
        ),
        "allows it, on the Mac that takes requests",
    );
    ui::done(
        Mark::Ok,
        &format!(
            "The key for direct requests is {}.",
            ui::tilde(&ctx.home, &key_path(ctx))
        ),
    );
    Ok(0)
}

pub struct Letter {
    pub sent: Sent,
    pub message: Vec<u8>,
    fleet: Fleet,
}

pub fn commit_to_name(ctx: &Ctx, command: &str) -> Result<Option<String>> {
    named_commit(ctx, &remote_name(ctx), command)
}

pub fn write(ctx: &Ctx, machines: &[String], ask: &Ask, commit: Option<String>) -> Result<Letter> {
    let fleet = read_fleet(ctx)?;
    let (req, ceiling) = new_request(ctx, machines, ask, commit)?;
    let mut payload = serde_json::to_vec_pretty(&req)?;
    payload.push(b'\n');
    let signature = sign(ctx, &payload, ask.key.as_deref())?;
    remember_sent(ctx, req.seq, ceiling);
    let digest = digest(&[&payload]);
    let message = serde_json::to_vec(&Message {
        heimr: FORMAT,
        request: String::from_utf8(payload)?,
        signature: String::from_utf8(signature)?,
    })?;
    if message.len() > MAX_MESSAGE {
        bail!("the request names too many Macs for one direct request; --machines asks fewer at a time");
    }
    Ok(Letter {
        sent: Sent {
            req,
            digest,
            held: Vec::new(),
            doubt: None,
            reported: BTreeMap::new(),
        },
        message,
        fleet,
    })
}

pub fn read(
    ctx: &Ctx,
    machine: &str,
    letter: &Letter,
    reply: &Reply,
) -> Result<Box<Report>, String> {
    let (report, signature) = match reply {
        Reply::Report { report, signature } => (report, signature),
        Reply::Refused(why) if why.is_empty() => {
            return Err(format!(
                "refused without a reason, because remote control is off there or has run out, that Mac does not allow the key this Mac signs with, or another connection was in the way; heimr remote status on {machine} shows which"
            ))
        }
        Reply::Refused(why) | Reply::Unanswered(why) => {
            return Err(format!("refused: {}", ui::foreign(why, FOREIGN_TEXT)));
        }
    };
    if report.len() as u64 > MAX_BLOB {
        return Err("its report is larger than heimr reads".into());
    }
    let signed = (report.as_bytes(), signature.as_bytes());
    let mut report = genuine(ctx, machine, signed, &letter.fleet)?;
    if !answers(&report, letter) {
        return Err("its report does not answer this request".into());
    }
    compare_with_pushed(ctx, &mut report);
    Ok(report)
}

pub fn remember_answers(ctx: &Ctx, letter: &Letter, answers: &[(&String, &Report)]) {
    if answers.is_empty() {
        return;
    }
    let kept = with_fleet(ctx, |fleet| {
        for (machine, report) in answers {
            if fleet.trusted.get(*machine) != letter.fleet.trusted.get(*machine) {
                continue;
            }
            let before = letter.fleet.seen.get(*machine);
            let clock_went_back = before.is_some_and(|at| report.at < *at);
            let latest = fleet.seen.entry(machine.to_string()).or_insert(0);
            if clock_went_back || report.at >= *latest {
                *latest = report.at;
                fleet.answers.insert(machine.to_string(), (*report).clone());
            }
        }
        Ok(())
    });
    if let Err(e) = kept {
        ui::warn(&format!("{e:#}"));
    }
}

fn answers(report: &Report, letter: &Letter) -> bool {
    report.answer.as_ref().is_some_and(|a| {
        a.seq == letter.sent.req.seq && a.digest.as_deref() == Some(letter.sent.digest.as_str())
    })
}
