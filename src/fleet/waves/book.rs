use super::*;
use crate::remote::Instead;
use serde::{Deserialize, Serialize};

const FORMAT: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Way {
    Repository,
    Direct,
    Ssh,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Terms {
    pub way: Way,
    pub areas: Vec<String>,
    pub new: bool,
    pub wait: u64,
    pub expires: u64,
    pub parallel: usize,
    pub key: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Turn {
    Asked,
    Done,
    Failed,
    NoRequest,
    Skipped,
    TakenBack,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mac {
    pub turn: Turn,
    pub said: String,
    pub seq: u64,
    pub digest: String,
    pub expires: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_run: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Match {
    Yes,
    Maybe,
    No,
}

pub const APPLIED_NOTHING: &str = "nothing applied, ";

impl Mac {
    pub fn with(turn: Turn, said: impl Into<String>) -> Mac {
        Mac {
            turn,
            said: said.into(),
            seq: 0,
            digest: String::new(),
            expires: 0,
            run: None,
            earlier: Vec::new(),
            no_run: false,
            unsure: false,
            reported: None,
        }
    }

    pub fn asked(m: &str, sent: &Sent) -> Mac {
        Mac {
            seq: sent.req.seq,
            digest: sent.digest.clone(),
            expires: sent.req.expires,
            unsure: sent.doubt.is_some(),
            reported: sent.reported.get(m).copied(),
            ..Mac::with(Turn::Asked, "")
        }
    }

    pub fn passed(&self) -> bool {
        matches!(self.turn, Turn::Done | Turn::Skipped)
    }

    pub fn may_still_run(&self, now: u64) -> bool {
        self.turn == Turn::Asked && self.seq > 0 && self.expires > now
    }

    pub fn is_awaited(&self, now: u64) -> bool {
        self.may_still_run(now) && !self.unsure
    }

    pub fn text(&self, now: u64) -> String {
        let or = |text: &str| {
            if self.said.is_empty() {
                text.to_string()
            } else {
                self.said.clone()
            }
        };
        match self.turn {
            Turn::Done => or("applied"),
            Turn::Failed => or("failed"),
            Turn::TakenBack if self.unsure => format!(
                "{}, and may have been reverted since; heimr cannot determine whether an undo there reverted this commit",
                or("applied")
            ),
            Turn::TakenBack => format!("{}, reverted since", or("applied")),
            Turn::NoRequest => format!("received no request: {}", self.said),
            Turn::Skipped => format!("skipped: {}", self.said),
            Turn::Asked if self.seq == 0 => {
                "no answer; heimr was cut off while it asked, so that Mac may or may not have applied"
                    .into()
            }
            Turn::Asked if self.unsure => {
                let said = or("no answer");
                let mut text = format!("{said}; the connection broke while heimr sent the request, so that Mac may or may not have applied");
                if self.expires > now {
                    let until = agent::local_time(self.expires);
                    text.push_str(&format!(", and a request that arrived remains valid until {until}"));
                }
                text
            }
            Turn::Asked if self.expires <= now => {
                format!("{}; the request has expired", or("no answer"))
            }
            Turn::Asked => format!(
                "{}; the request remains valid until {}",
                or("no answer yet"),
                agent::local_time(self.expires)
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Book {
    pub heimr: u32,
    pub commit: String,
    pub started: u64,
    pub terms: Terms,
    pub waves: Vec<Vec<String>>,
    pub current: usize,
    pub macs: BTreeMap<String, Mac>,
    pub stopped: Option<u64>,
}

pub fn path(ctx: &Ctx) -> std::path::PathBuf {
    remote::beside_state(ctx, "rollout")
}

pub fn lock(ctx: &Ctx) -> Result<Option<crate::system::Lock>> {
    ctx.sys.try_lock(&path(ctx).with_extension("lock"))
}

pub(super) fn applied_before(a: &Answer) -> usize {
    if a.left.iter().any(|l| remote::left_taken_back(l)) {
        return 0;
    }
    a.earlier.values().fold(0, |sum, n| sum.saturating_add(*n))
}

pub(super) fn in_an_earlier_run(count: usize) -> String {
    format!("applied {count} in an earlier run")
}

pub(super) fn nothing_applied(a: &Answer, areas: &[String]) -> Option<String> {
    let asked = |l: &&String| {
        let area = remote::left_in_kept_area(l).filter(|_| !areas.is_empty());
        area.is_none_or(|area| areas.iter().any(|a| a == area.name()))
    };
    let left: Vec<String> = a.left.iter().filter(asked).cloned().collect();
    let undecided =
        remote::left_unnamed(&left) > 0 || left.iter().any(|l| remote::left_undecided(l));
    (undecided && a.applied.is_empty() && applied_before(a) == 0)
        .then(|| format!("{APPLIED_NOTHING}{}", named_left(&left)))
}

const NAMED: usize = 5;

fn named_left(left: &[String]) -> String {
    let unnamed = remote::left_unnamed(left);
    let listed = &left[..left.len() - usize::from(unnamed > 0)];
    if listed.is_empty() {
        return format!("{unnamed} left there; heimr status on that Mac shows the reason");
    }
    let (mut lines, others): (Vec<&String>, Vec<&String>) =
        listed.iter().partition(|l| remote::left_undecided(l));
    lines.extend(others);
    let mut reasons: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in lines.iter().take(NAMED) {
        let (why, label) = match remote::left_new(line) {
            Some(label) => ("new, only a rollout started with --new takes it", label),
            None => line.split_once(": ").unwrap_or((line, "")),
        };
        match reasons.iter_mut().find(|(known, _)| *known == why) {
            Some((_, labels)) => labels.push(label),
            None => reasons.push((why, vec![label])),
        }
    }
    let shown = reasons
        .iter()
        .map(|(why, labels)| format!("{why}: {}", labels.join(", ")));
    let mut text = format!(
        "{} left there; {}",
        listed.len() + unnamed,
        shown.collect::<Vec<_>>().join("; ")
    );
    match listed.len().saturating_sub(NAMED) + unnamed {
        0 => {}
        more => text.push_str(&format!(" and {more} more")),
    }
    text
}

const OVERTAKEN: &str =
    "it has answered a newer request since, so no answer to this one will come; --retry asks again";

fn overtaken(seen: Option<&Seen>, sent: &Sent) -> bool {
    let Some(Seen::Trusted(r)) = seen else {
        return false;
    };
    let waits = r.put_off.as_ref() == Some(&sent.digest);
    !waits && remote::reported_since(r, sent) && remote::highest_used(r) > sent.req.seq
}

impl Book {
    pub fn new(commit: String, waves: Vec<Vec<String>>, terms: Terms) -> Book {
        Book {
            heimr: FORMAT,
            commit,
            started: agent::now(),
            terms,
            waves,
            current: 0,
            macs: BTreeMap::new(),
            stopped: None,
        }
    }

    pub fn load(ctx: &Ctx) -> Result<Option<Book>> {
        let path = path(ctx);
        let Some(bytes) = ctx.sys.read(&path)? else {
            return Ok(None);
        };
        let damaged = || {
            anyhow::anyhow!(
                "{} is damaged, so heimr cannot determine which Macs a rollout has reached; heimr fleet status shows what each Mac has, and moving the file away lets a new rollout start",
                ui::tilde(&ctx.home, &path)
            )
        };
        let loose: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| damaged())?;
        if loose["heimr"].as_u64().is_some_and(|v| v > FORMAT.into()) {
            anyhow::bail!(
                "a newer heimr started the rollout in {}; continue with that one",
                ui::tilde(&ctx.home, &path)
            );
        }
        let book: Book = serde_json::from_value(loose).map_err(|_| damaged())?;
        if !remote::full_commit(&book.commit) || !book.adds_up() {
            return Err(damaged());
        }
        Ok(Some(book))
    }

    fn adds_up(&self) -> bool {
        self.waves.get(..=self.current).is_some_and(|begun| {
            let mut asked = begun.iter().flatten();
            asked.all(|m| self.macs.contains_key(m))
        })
    }

    pub fn save(&self, ctx: &Ctx) -> Result<()> {
        remote::write_atomic(ctx, &path(ctx), &serde_json::to_vec_pretty(self)?)
    }

    pub fn wave(&self) -> &[String] {
        &self.waves[self.current]
    }

    pub fn next_wave(&self) -> Option<usize> {
        (self.current + 1..self.waves.len()).find(|at| !self.waves[*at].is_empty())
    }

    pub fn is_last(&self) -> bool {
        self.next_wave().is_none()
    }

    pub fn waiting_for(&self) -> Vec<String> {
        let passed = |m: &&String| self.macs.get(*m).is_some_and(Mac::passed);
        let begun = self.waves[..=self.current].iter().flatten();
        begun.filter(|m| !passed(m)).cloned().collect()
    }

    pub fn took_back(&self, m: &str) -> bool {
        self.macs.get(m).is_some_and(|m| m.turn == Turn::TakenBack)
    }

    pub fn is_its_run(&self, m: &str, undone: Option<u64>) -> Match {
        let done = |mac: &&Mac| mac.turn == Turn::Done;
        let Some(mac) = self.macs.get(m).filter(done) else {
            return Match::No;
        };
        let by_ssh = self.terms.way == Way::Ssh;
        if undone.is_some_and(|at| mac.earlier.contains(&at)) {
            return Match::Yes;
        }
        match (mac.run, undone) {
            _ if mac.no_run => Match::No,
            (Some(run), Some(at)) if run == at => Match::Yes,
            (Some(_), Some(_)) => Match::No,
            (_, None) => Match::Maybe,
            (None, Some(at)) if by_ssh && at >= self.started => Match::Maybe,
            (None, Some(_)) => Match::No,
        }
    }

    pub fn note_taken_back(&mut self, m: &str, unsure: bool) {
        let mac = self.macs.get_mut(m).filter(|mac| mac.turn == Turn::Done);
        if let Some(mac) = mac {
            mac.turn = Turn::TakenBack;
            mac.unsure = unsure;
        }
    }

    fn undone_in(&self, m: &str, r: &Report) -> Match {
        let runs = r.undo.iter().flat_map(|last| last.taken.keys());
        let all: Vec<Match> = runs.map(|at| self.is_its_run(m, Some(*at))).collect();
        let first = [Match::Yes, Match::Maybe]
            .into_iter()
            .find(|m| all.contains(m));
        first.unwrap_or(Match::No)
    }

    fn applied(&self) -> Vec<String> {
        if !self.is_open() {
            return Vec::new();
        }
        let done = self.macs.iter().filter(|(_, mac)| mac.turn == Turn::Done);
        done.map(|(m, _)| m.clone()).collect()
    }

    pub fn is_open(&self) -> bool {
        self.stopped.is_none() && !(self.is_last() && self.waiting_for().is_empty())
    }

    pub fn short(&self) -> &str {
        self.commit.get(..7).unwrap_or(&self.commit)
    }

    pub fn place(&self) -> String {
        format!("wave {} of {}", self.current + 1, self.waves.len())
    }

    pub fn judge(&self, seen: Option<&Seen>, a: &Answer) -> Mac {
        if a.outcome != "done" {
            return Mac::with(Turn::Failed, answer_line(a));
        }
        let Some(at) = a.at.as_deref() else {
            return Mac::with(Turn::Failed, "its answer names no commit");
        };
        if at != self.commit {
            let there: String = at.chars().take(7).collect();
            return Mac::with(
                Turn::Failed,
                format!(
                    "it answered for commit {there}, and this rollout is for {}",
                    self.short()
                ),
            );
        }
        if a.waits || waits_there(&self.terms.areas, seen) {
            return Mac::with(
                Turn::Failed,
                "no user was logged in at its screen, so its settings still wait",
            );
        }
        if let Some(why) = nothing_applied(a, &self.terms.areas) {
            return Mac::with(Turn::Failed, why);
        }
        let mut said = match applied_before(a) {
            before if before > 0 && a.applied.is_empty() => in_an_earlier_run(before),
            _ => answer_line(a),
        };
        if !a.left.is_empty() {
            said.push_str(&format!(", {} left there", a.left.len()));
        }
        Mac {
            run: a.run,
            earlier: a.earlier.keys().copied().collect(),
            ..Mac::with(Turn::Done, said)
        }
    }

    pub fn take(&mut self, m: &str, look: &remote::Look, (sent, gone): (&Sent, &Instead)) {
        let answered = match outcome(look, m, sent, gone) {
            None if overtaken(look.seen.get(m), sent) => Mac {
                seq: sent.req.seq,
                digest: sent.digest.clone(),
                expires: sent.req.expires,
                ..Mac::with(Turn::Failed, OVERTAKEN)
            },
            None => return,
            Some(Ok(a)) => Mac {
                seq: sent.req.seq,
                digest: sent.digest.clone(),
                expires: sent.req.expires,
                ..self.judge(look.seen.get(m), a)
            },
            Some(Err(why)) => {
                let seen = look.seen.get(m);
                let read_instead = |there: &Option<String>| {
                    remote::read_instead(seen, sent, there.as_deref()).is_some()
                };
                let final_word =
                    matches!(seen, Some(Seen::Trusted(_))) && gone.get(m).is_none_or(read_instead);
                Mac {
                    turn: if final_word {
                        Turn::Failed
                    } else {
                        Turn::Asked
                    },
                    said: ui::as_typed(&why, "heimr fleet"),
                    unsure: !final_word && self.macs.get(m).is_some_and(|mac| mac.unsure),
                    ..Mac::asked(m, sent)
                }
            }
        };
        self.macs.insert(m.to_string(), answered);
    }

    fn sent_to(&self, m: &str) -> Option<Sent> {
        let mac = self.macs.get(m)?;
        (mac.turn == Turn::Asked && mac.seq > 0).then(|| Sent {
            req: Request {
                machines: vec![m.to_string()],
                command: "apply".into(),
                seq: mac.seq,
                expires: mac.expires,
                at: Some(self.commit.clone()),
                ..Default::default()
            },
            digest: mac.digest.clone(),
            held: Vec::new(),
            doubt: None,
            reported: mac
                .reported
                .map(|at| (m.to_string(), at))
                .into_iter()
                .collect(),
        })
    }

    fn settle_doubt(&mut self, ctx: &Ctx, (m, sent): &(String, Sent)) {
        let unsure = |mac: &&mut Mac| mac.turn == Turn::Asked && mac.unsure;
        if let Some(mac) = self.macs.get_mut(m).filter(unsure) {
            mac.unsure = !remote::lies_there(ctx, m, sent);
        }
    }

    fn is_silent(&self, look: &remote::Look, (m, sent): &(String, Sent)) -> bool {
        let seen = look.seen.get(m);
        matches!(seen, Some(Seen::Trusted(_)))
            && !self.macs.get(m).is_some_and(|mac| mac.unsure)
            && !overtaken(seen, sent)
            && outcome(look, m, sent, &Instead::new()).is_none()
    }

    fn passed_over(&self, ctx: &Ctx, look: &remote::Look, asked: &[(String, Sent)]) -> Instead {
        if self.terms.way != Way::Repository {
            return Instead::new();
        }
        let silent = asked.iter().filter(|pair| self.is_silent(look, pair));
        let silent: Vec<(&str, &Sent)> = silent.map(|(m, sent)| (m.as_str(), sent)).collect();
        let mut gone = remote::replaced(ctx, &silent);
        gone.retain(|m, there| {
            let sent = silent.iter().find(|(name, _)| name == m).map(|(_, s)| *s);
            let there = there.as_deref();
            sent.is_some_and(|s| remote::read_instead(look.seen.get(m), s, there).is_some())
        });
        gone
    }

    pub fn refresh(&mut self, ctx: &Ctx) {
        let asked: Vec<(String, Sent)> = self
            .macs
            .keys()
            .filter_map(|m| Some((m.clone(), self.sent_to(m)?)))
            .collect();
        let applied = self.applied();
        let mut names: Vec<String> = asked.iter().map(|(m, _)| m.clone()).collect();
        names.extend(applied);
        if names.is_empty() {
            return;
        }
        let look = match remote::reports(ctx, &names) {
            Ok(look) => look,
            Err(e) => {
                ui::warn(&format!(
                    "heimr could not look for new answers, so the following shows the last known answers: {e:#}"
                ));
                return;
            }
        };
        let gone = self.passed_over(ctx, &look, &asked);
        for (m, sent) in &asked {
            if !matches!(look.seen.get(m), Some(Seen::Untrusted(_))) {
                self.take(m, &look, (sent, &gone));
            }
        }
        for pair in &asked {
            self.settle_doubt(ctx, pair);
        }
        for m in &names {
            let Some(Seen::Trusted(r)) = look.seen.get(m) else {
                continue;
            };
            let undone = self.undone_in(m, r);
            if undone != Match::No {
                self.note_taken_back(m, undone == Match::Maybe);
            }
        }
    }
}
