use super::*;

const TRIES: usize = 4;

#[derive(Debug, Default, Clone)]
pub struct There {
    pub report: Option<String>,
    pub request: bool,
    pub waits: Option<(String, u64)>,
    pub from: Option<String>,
}

impl There {
    pub fn is_empty(&self) -> bool {
        self.report.is_none() && !self.request
    }
}

fn signed_here(ctx: &Ctx, commit: &str, machine: &str, body: Option<&[u8]>) -> bool {
    let own = load_fleet(ctx).signer.map(|signer| signer.line);
    let own = own.and_then(|line| parse_key(&line).ok());
    let signature = held(ctx, commit, &signature_path(machine));
    let (Some(own), Some(body), Some(signature)) = (own, body, signature) else {
        return false;
    };
    signed_in(ctx, &own, NAMESPACE, body, &signature).unwrap_or(false)
}

fn answered_another(ctx: &Ctx, report: &Report) -> Option<String> {
    let own = parse_key(&load_fleet(ctx).signer?.line).ok()?;
    let own = fingerprint(&own);
    let answers = [&report.answer, &report.counted].into_iter().flatten();
    let mut others = answers.filter(|a| !a.by.is_empty() && !a.by.contains(&own));
    others.next().map(|a| a.by.clone())
}

pub fn look(ctx: &Ctx, machine: &str) -> Result<There> {
    let remote = remote_name(ctx);
    let mut there = There {
        report: remote_tip(ctx, &remote, &report_branch(machine))?,
        ..Default::default()
    };
    let Some(commit) = fetch_branch(ctx, &remote, REQUESTS)? else {
        return Ok(there);
    };
    let body = held(ctx, &commit, &request_path(machine));
    there.request = body.is_some() || held(ctx, &commit, &signature_path(machine)).is_some();
    let request: Option<Request> = body.as_ref().and_then(|b| serde_json::from_slice(b).ok());
    there.from = request
        .as_ref()
        .filter(|r| !r.by.is_empty() && r.by != ctx.machine)
        .filter(|_| !signed_here(ctx, &commit, machine, body.as_deref()))
        .map(|r| ui::foreign(&r.by, FOREIGN_TEXT));
    there.waits = request
        .filter(|r| r.expires > agent::now())
        .map(|r| (ui::foreign(&r.command, FOREIGN_TEXT), r.expires));
    Ok(there)
}

pub fn has_requests(ctx: &Ctx) -> bool {
    let fetched = format!("refs/remotes/{}/{REQUESTS}", remote_name(ctx));
    let known = [local_ref(REQUESTS), fetched];
    known.iter().any(|name| ref_commit(ctx, name).is_some())
}

pub fn unanswered(ctx: &Ctx, machine: &str) -> Option<(String, u64)> {
    let commit = fetch_branch(ctx, &remote_name(ctx), REQUESTS).ok()??;
    let asked = [machine.to_string()];
    let open = waiting_requests(ctx, &commit, &asked, &mut Checked::default());
    let (_, request, _) = open.into_iter().next()?;
    Some((ui::foreign(&request.command, FOREIGN_TEXT), request.expires))
}

fn held(ctx: &Ctx, commit: &str, path: &str) -> Option<Vec<u8>> {
    read_blob(ctx, commit, path).ok().flatten()
}

pub fn drop_report(ctx: &Ctx, machine: &str) -> Result<()> {
    let remote = remote_name(ctx);
    let branch = report_branch(machine);
    let mut said = String::new();
    for _ in 0..TRIES {
        let Some(tip) = remote_tip(ctx, &remote, &branch)? else {
            for local in [local_ref(&branch), report_ref(machine)] {
                let _ = git(ctx, &["update-ref", "-d", &local]);
            }
            return Ok(());
        };
        let lease = format!("--force-with-lease=refs/heads/{branch}:{tip}");
        let target = format!(":refs/heads/{branch}");
        let pushed = git_net(ctx, &["push", "--quiet", &lease, &remote, &target])?;
        if !pushed.ok() {
            said = first_line(&pushed.stderr);
        }
    }
    bail!("{remote} still has the branch {branch}: {said}")
}

pub fn drop_request(ctx: &Ctx, machine: &str) -> Result<()> {
    let remote = remote_name(ctx);
    let line = Line {
        remote: &remote,
        branch: REQUESTS,
        ssh: None,
    };
    let message = format!("heimr: no more requests for {machine}");
    let gone = [request_path(machine), signature_path(machine)];
    keep_pushing(ctx, line, None, &mut |old| {
        let change = Change {
            files: &[],
            gone: &gone,
            message: &message,
        };
        push_change(ctx, line, old, &change)
    })
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum Heimr {
    #[default]
    Unsaid,
    Older(String),
    Current,
}

#[derive(Debug, Default)]
pub struct LastReport {
    pub stopped: bool,
    pub heimr: Heimr,
    pub called: Option<String>,
    pub answers: Option<String>,
}

pub fn last_report(ctx: &Ctx, machine: &str) -> Result<LastReport> {
    let mut look = reports(ctx, &[machine.to_string()])?;
    Ok(match look.seen.remove(machine) {
        Some(Seen::Untrusted(why)) if look.unfetched.contains(machine) => bail!("{why}"),
        Some(Seen::Trusted(r)) => LastReport {
            stopped: stopped(&r),
            heimr: older_heimr(&r).map_or(Heimr::Current, Heimr::Older),
            called: r.called.clone(),
            answers: answered_another(ctx, &r),
        },
        _ => LastReport::default(),
    })
}

pub fn unread(machine: &str, why: &str) -> String {
    format!(
        "heimr could not read the last report of {machine}, so it cannot determine whether remote control is off there or which heimr runs there: {why}"
    )
}

struct Voice {
    print: String,
    at: u64,
    lasts: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    Earlier,
    Ahead,
    TwoMacs,
    OwnKey,
    Uses,
    Unheard,
}

pub struct Macs {
    own: String,
    fleet: Fleet,
    heard: BTreeMap<String, Voice>,
    missed: Option<String>,
}

fn blob(line: &str) -> Option<&str> {
    line.split_whitespace().nth(1)
}

impl Macs {
    pub fn noted(ctx: &Ctx) -> Result<Macs> {
        Ok(Macs {
            own: ctx.machine.clone(),
            fleet: read_fleet(ctx)?,
            heard: BTreeMap::new(),
            missed: None,
        })
    }

    pub fn look(ctx: &Ctx, going: &[&str]) -> Result<Macs> {
        let mut macs = Macs::noted(ctx)?;
        let trusted = macs.fleet.trusted.iter();
        let trusted = trusted.filter(|(name, _)| {
            let goes = |gone: &&str| *gone == *name || macs.is_same(gone, name);
            going.iter().any(goes)
        });
        let prints: BTreeSet<String> = trusted.map(|(_, print)| print.clone()).collect();
        match hear(ctx, &prints) {
            Ok(heard) => macs.heard = heard,
            Err(e) => macs.missed = Some(format!("{e:#}")),
        }
        Ok(macs)
    }

    pub fn missed(&self) -> Option<&str> {
        self.missed.as_deref()
    }

    fn at(&self, name: &str, print: &String) -> Option<u64> {
        let heard = self.heard.get(name).filter(|voice| voice.print == *print);
        let seen = self.fleet.seen.get(name).copied();
        let seen = seen.filter(|_| self.fleet.trusted.get(name) == Some(print));
        heard.map(|voice| voice.at).max(seen)
    }

    fn is_heard(&self, name: &str, print: &String) -> bool {
        let voice = self.heard.get(name);
        voice.is_some_and(|voice| voice.print == *print)
    }

    fn is_recent(&self, name: &str, print: &String) -> bool {
        let lasts = self.heard.get(name).map_or(0, |voice| voice.lasts);
        let at = self.at(name, print).unwrap_or(0);
        agent::now().saturating_sub(at) <= lasts
    }

    fn may_go_on_as(&self, other: &str, name: &str, print: &String) -> bool {
        let own = self.at(name, print).filter(|at| *at <= latest_time());
        self.is_recent(other, print) || self.at(other, print) >= own
    }

    fn was(&self, name: &str, other: &str) -> bool {
        self.fleet.renamed.get(name).is_some_and(|before| {
            before.name == other || before.via.iter().any(|between| between == other)
        })
    }

    fn is_same(&self, one: &str, other: &str) -> bool {
        if [one, other].contains(&self.own.as_str()) {
            return false;
        }
        match [one, other].map(|name| self.fleet.trusted.get(name)) {
            [Some(one), Some(other)] => one == other,
            _ => self.was(one, other) || self.was(other, one),
        }
    }

    pub fn other_names(&self, name: &str) -> Vec<(String, Standing)> {
        let trusted = &self.fleet.trusted;
        let known: BTreeSet<&String> = trusted.keys().chain(self.heard.keys()).collect();
        let others = known.into_iter().filter(|other| *other != name);
        others
            .filter(|other| self.is_same(name, other))
            .filter_map(|other| {
                let print = trusted.get(name).or(trusted.get(other))?;
                Some((other.clone(), self.standing(other, name, print)))
            })
            .collect()
    }

    pub fn strangers(&self, name: &str) -> Option<(&str, Vec<String>)> {
        let print = self.fleet.trusted.get(name)?;
        let unknown = |other: &&String| {
            **other != self.own
                && !self.fleet.trusted.contains_key(*other)
                && !self.is_same(name, other)
        };
        let others = self.heard.keys().filter(unknown);
        let others = others.filter(|other| self.is_heard(other, print));
        let others = others.filter(|other| self.may_go_on_as(other, name, print));
        Some((print, others.cloned().collect()))
    }

    pub fn sounds_like<'a>(&self, name: &str, going: &[&'a str]) -> Option<&'a str> {
        let print = &self.heard.get(name)?.print;
        let signs = |other: &&&str| self.fleet.trusted.get(**other) == Some(print);
        let mut others = going.iter().filter(|other| **other != name);
        others.find(signs).copied()
    }

    pub fn ahead<'a>(&self, names: [&'a str; 2]) -> Option<(&'a str, u64)> {
        let print = names
            .iter()
            .find_map(|name| self.fleet.trusted.get(*name))?;
        let dated = |name: &'a str| Some((name, self.at(name, print)?));
        let mut dated = names.into_iter().filter_map(dated);
        dated.find(|(_, at)| *at > latest_time())
    }

    fn standing(&self, other: &str, name: &str, print: &String) -> Standing {
        let earlier = self.was(name, other);
        let [own, others] = [name, other].map(|name| self.blob(name));
        let heard = self.is_heard(other, print);
        let older = heard && self.at(other, print) < self.at(name, print);
        let ahead = heard && self.ahead([name, other]).is_some();
        if earlier || (older && !ahead && !self.is_recent(other, print)) {
            Standing::Earlier
        } else if own.is_some() && others.is_some() && own != others {
            Standing::OwnKey
        } else if ahead {
            Standing::Ahead
        } else if older {
            Standing::TwoMacs
        } else if heard {
            Standing::Uses
        } else {
            Standing::Unheard
        }
    }

    fn blob(&self, name: &str) -> Option<&str> {
        self.fleet.deploy_keys.get(name).and_then(|line| blob(line))
    }

    fn offered_blob(&self, name: &str) -> Option<&str> {
        if self.controls(name) {
            return None;
        }
        self.fleet
            .offered_keys
            .get(name)?
            .last()
            .and_then(|l| blob(l))
    }

    pub fn controls(&self, name: &str) -> bool {
        self.fleet.controls(name)
    }

    pub fn offered_keys(&self, name: &str) -> Vec<Key> {
        let lines = self.fleet.offered_keys.get(name).into_iter().flatten();
        lines.filter_map(|line| parse_key(line).ok()).collect()
    }

    pub fn deploy_key(&self, name: &str) -> Option<Key> {
        self.key_noted(name, |other| self.is_same(name, other))
    }

    pub fn own_deploy_key(&self, name: &str) -> Option<Key> {
        self.key_noted(name, |other| self.was(name, other) || self.was(other, name))
    }

    fn key_noted(&self, name: &str, counts: impl Fn(&str) -> bool) -> Option<Key> {
        let noted = &self.fleet.deploy_keys;
        let mut others = noted.iter().filter(|(other, _)| counts(other));
        let line = noted.get(name).or_else(|| Some(others.next()?.1));
        match line {
            Some(line) => parse_key(line).ok(),
            None if self.controls(name) => None,
            None => self.offered_keys(name).pop(),
        }
    }

    pub fn shared_with(&self, name: &str, key: &Key) -> Vec<&str> {
        let noted = self.fleet.deploy_keys.keys().map(String::as_str);
        noted
            .filter(|other| self.blob(other) == Some(&key.blob))
            .filter(|other| *other != name && !self.is_same(name, other))
            .collect()
    }

    pub fn lose_with(&self, name: &str, key: &Key, going: &[&str]) -> Vec<String> {
        let uses = |other: &&String| match self.blob(other) {
            Some(own) => own == key.blob,
            None => self.is_same(name, other) && !self.was(name, other),
        };
        let noted = self.fleet.deploy_keys.keys();
        let known: BTreeSet<&String> = self.fleet.trusted.keys().chain(noted).collect();
        let others = known.into_iter().filter(|other| *other != name);
        let others = others.filter(|other| !going.contains(&other.as_str()));
        others.filter(uses).cloned().collect()
    }

    pub fn told_with<'a>(&self, name: &str, going: &[&'a str]) -> Option<&'a str> {
        let held = |name: &str| self.blob(name).or_else(|| self.offered_blob(name));
        let own = held(name);
        let same = |other: &&&str| match own {
            Some(_) => held(other) == own,
            None => **other == name || self.is_same(name, other),
        };
        let same: Vec<&str> = going.iter().filter(same).copied().collect();
        let noted = same.iter().rfind(|other| self.blob(other).is_some());
        noted
            .or(same.last())
            .copied()
            .filter(|other| *other != name)
    }
}

fn voice(
    ctx: &Ctx,
    machine: &str,
    commit: &str,
    prints: &BTreeSet<String>,
) -> Result<Option<Voice>> {
    let read = |path: &str| read_blob(ctx, commit, path).ok().flatten();
    let Some(body) = read(&report_path(machine)) else {
        let there = git(ctx, &["cat-file", "-e", &format!("{commit}^{{commit}}")])?;
        if !there.ok() {
            bail!("the report of {machine} changed while heimr read it");
        }
        return Ok(None);
    };
    let said: serde_json::Value = serde_json::from_slice(&body).unwrap_or_default();
    let key = said["key"].as_str().and_then(|k| parse_key(k).ok());
    let Some(key) = key.filter(|key| prints.contains(&fingerprint(key))) else {
        return Ok(None);
    };
    let Some(signature) = read(&report_signature_path(machine)) else {
        return Ok(None);
    };
    if said["machine"] != machine || !signed_by(ctx, &key, &body, &signature)? {
        return Ok(None);
    }
    let at = said["at"].as_u64().unwrap_or_default();
    let report = serde_json::from_value::<Report>(said).ok();
    Ok(Some(Voice {
        print: fingerprint(&key),
        at,
        lasts: report.map_or(MAX_STALE_SECS, |report| renewed_within(&report)),
    }))
}

fn hear(ctx: &Ctx, prints: &BTreeSet<String>) -> Result<BTreeMap<String, Voice>> {
    let remote = remote_name(ctx);
    let mut listed = listed_tips(ctx, &remote, &[format!("{REPORTS}/*")])?;
    listed.retain(|branch, _| said_by(branch).is_some());
    if listed.is_empty() {
        return Ok(BTreeMap::new());
    }
    let branches: Vec<String> = listed.keys().map(|b| format!("refs/heads/{b}")).collect();
    let flags = [
        "fetch",
        "--quiet",
        "--no-tags",
        "--no-write-fetch-head",
        "--refmap=",
    ];
    let mut args = flags.to_vec();
    args.push(&remote);
    args.extend(branches.iter().map(String::as_str));
    let fetched = git_net(ctx, &args)?;
    if !fetched.ok() {
        bail!(
            "git fetch of the reports from {remote} failed: {}",
            first_line(&fetched.stderr)
        );
    }
    let mut heard = BTreeMap::new();
    for (name, commit) in listed.iter().filter_map(|(b, c)| Some((said_by(b)?, c))) {
        if let Some(voice) = voice(ctx, &name, commit, prints)? {
            heard.insert(name, voice);
        }
    }
    Ok(heard)
}

fn said_by(branch: &str) -> Option<String> {
    name_of_branch(branch.strip_prefix(REPORTS)?.strip_prefix('/')?)
}

pub fn note_key_for(ctx: &Ctx, machine: &str, other: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        if let Some(line) = f.deploy_keys.get(machine).cloned() {
            f.deploy_keys.entry(other.to_string()).or_insert(line);
        }
        Ok(())
    })
}

pub fn pass_offers_on(ctx: &Ctx, machine: &str, other: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        if let Some(lines) = f.offered_keys.remove(machine) {
            f.offered_keys
                .entry(other.to_string())
                .or_default()
                .extend(lines);
        }
        Ok(())
    })
}

fn holds(line: &str, key: &Key) -> bool {
    blob(line) == Some(&key.blob)
}

fn drop_offers_of(offered: &mut BTreeMap<String, Vec<String>>, key: &Key) {
    offered.retain(|_, lines| {
        lines.retain(|line| !holds(line, key));
        !lines.is_empty()
    });
}

fn key_of_an_agent(line: &str) -> Result<Option<Key>> {
    let key = parse_key(line)?;
    Ok(Some(key).filter(|key| key.comment.starts_with("heimr agent ")))
}

pub fn note_offered_key(ctx: &Ctx, machine: &str, line: &str) -> Result<()> {
    let Some(key) = key_of_an_agent(line)? else {
        return Ok(());
    };
    with_fleet(ctx, |f| {
        let noted = f.deploy_keys.get(machine);
        if noted.is_some_and(|line| holds(line, &key)) {
            return Ok(());
        }
        let lines = f.offered_keys.entry(machine.to_string()).or_default();
        lines.retain(|line| !holds(line, &key));
        lines.push(key_line(&key));
        Ok(())
    })
}

pub fn note_deleted_key(ctx: &Ctx, key: &Key) -> Result<()> {
    with_fleet(ctx, |f| {
        f.deleted_keys.insert(fingerprint(key));
        Ok(())
    })
}

pub fn was_deleted(ctx: &Ctx, line: &str) -> bool {
    let print = parse_key(line).map(|key| fingerprint(&key));
    print.is_ok_and(|print| load_fleet(ctx).deleted_keys.contains(&print))
}

pub fn open_key(ctx: &Ctx, machine: &str, line: &str) -> Option<Key> {
    let key = parse_key(line).ok()?;
    let fleet = load_fleet(ctx);
    let offered = fleet.offered_keys.get(machine).into_iter().flatten();
    let kept = fleet.deploy_keys.get(machine);
    let kept = kept.filter(|_| !fleet.trusted.contains_key(machine));
    let mut open = offered.chain(kept);
    open.any(|line| holds(line, &key)).then_some(key)
}

pub fn also_used_by(ctx: &Ctx, machine: &str, key: &Key) -> Option<String> {
    let macs = Macs::noted(ctx).ok()?;
    let others = macs.shared_with(machine, key);
    others.first().map(|other| other.to_string())
}

pub fn with_open_keys(ctx: &Ctx) -> Vec<String> {
    let fleet = load_fleet(ctx);
    let noted = fleet.offered_keys.keys().chain(fleet.deploy_keys.keys());
    let open = noted.filter(|name| !fleet.trusted.contains_key(*name));
    open.cloned().collect::<BTreeSet<_>>().into_iter().collect()
}

pub fn tell_open_key(ctx: &Ctx, machine: &str) {
    if with_open_keys(ctx).iter().any(|name| name == machine) {
        ui::note(&open_keys_words(&[machine]));
    }
}

pub fn open_keys_words<N: AsRef<str>>(names: &[N]) -> String {
    let listed: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    format!(
        "heimr notes a deploy key for {}, and it may still be on the Git host; `heimr fleet remove {}` removes it",
        listed.join(", "),
        crate::output::quoted_names(names)
    )
}

pub fn remember_deploy_key(ctx: &Ctx, machine: &str, line: &str) -> Result<Option<Key>> {
    let Some(key) = key_of_an_agent(line)? else {
        return Ok(None);
    };
    let line = key_line(&key);
    let before = with_fleet(ctx, |f| {
        drop_offers_of(&mut f.offered_keys, &key);
        f.deleted_keys.remove(&fingerprint(&key));
        let before = f.deploy_keys.insert(machine.to_string(), line);
        let before = before.and_then(|line| parse_key(&line).ok());
        Ok(before.filter(|key| !f.deploy_keys.values().any(|line| holds(line, key))))
    })?;
    Ok(before)
}

pub fn forget_all_but_the_key(ctx: &Ctx, machine: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        f.trusted.remove(machine);
        f.answers.remove(machine);
        f.renamed.remove(machine);
        f.seen.entry(machine.to_string()).or_insert(0);
        Ok(())
    })
}

pub fn forget(ctx: &Ctx, machine: &str) -> Result<()> {
    with_fleet(ctx, |f| {
        f.trusted.remove(machine);
        f.seen.remove(machine);
        f.answers.remove(machine);
        f.deploy_keys.remove(machine);
        f.offered_keys.remove(machine);
        f.renamed.remove(machine);
        Ok(())
    })
}
