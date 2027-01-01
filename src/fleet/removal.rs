use super::*;
use crate::machines::removal::{section, Section};
use crate::names::{self, Group};
use crate::output::{named_command, quoted_names, shell_quote};
use crate::power;
use crate::remote::leaving::{self, Heimr, Macs, Standing, There};
use crate::remote::Key;
use crate::setup::{
    self, deploy_key_place_at, deploy_keys, deploy_keys_at, title_for, DeployKey, DeployKeys,
    KeyPlace, NoAnswer,
};
use std::path::PathBuf;

const PROBE_SECS: u64 = 10;
const NAMED: usize = 10;
const NOT_NOTED: &str = "heimr did not note its key when it was added";

pub struct Remove<'a> {
    pub names: &'a [String],
    pub web: Option<&'a str>,
    pub keep_section: bool,
    pub delete_key: bool,
    pub key_deleted: bool,
    pub yes: bool,
}

#[derive(Debug, Clone, Copy)]
struct How {
    keep_section: bool,
    delete_key: bool,
    key_deleted: bool,
}

impl How {
    fn plain(self) -> How {
        How {
            delete_key: false,
            key_deleted: false,
            ..self
        }
    }

    fn cut(self) -> How {
        How {
            delete_key: true,
            ..self.plain()
        }
    }

    fn told(self) -> How {
        How {
            key_deleted: true,
            ..self.plain()
        }
    }
}

enum Deploy {
    Nothing,
    Listed(DeployKey, Key),
    ByHand {
        what: String,
        why: String,
        noted: bool,
        no_host: bool,
    },
    Later {
        what: String,
        why: String,
    },
    Unconfirmed {
        what: String,
        why: String,
        web: String,
    },
    Unlisted {
        what: String,
        why: String,
    },
    Unclear {
        what: String,
        why: String,
        way: String,
    },
    StillListed {
        what: String,
        why: String,
    },
    Told {
        what: String,
        why: String,
    },
    Shared(String),
    Together(String),
    Unnoted {
        what: String,
        other: String,
    },
    GoesOn(Name),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Listing {
    Unknown,
    Listed,
    Unlisted,
}

struct Name {
    name: String,
    heard: bool,
}

struct Strangers {
    print: String,
    names: Vec<String>,
}

impl Deploy {
    fn on_your_word(self) -> Deploy {
        let (what, why) = match self {
            Deploy::ByHand {
                what, noted: false, ..
            } => (what, NOT_NOTED.to_string()),
            Deploy::ByHand { what, why, .. }
            | Deploy::Unconfirmed { what, why, .. }
            | Deploy::Unlisted { what, why } => (what, why),
            other => return other,
        };
        Deploy::Told { what, why }
    }

    fn stays_for_now(&self) -> bool {
        matches!(
            self,
            Deploy::Later { .. }
                | Deploy::Unlisted { .. }
                | Deploy::StillListed { .. }
                | Deploy::Unclear { .. }
                | Deploy::Unconfirmed { .. }
        )
    }

    fn fate(&self, name: &str, how: How) -> Option<String> {
        Some(match self {
            Deploy::Nothing => return None,
            Deploy::Listed(found, key) => format!(
                "{:?}, {}, is deleted from the Git host",
                found.title,
                remote::fingerprint(key)
            ),
            Deploy::ByHand { what, why, .. } => format!("{what} remains, because {why}"),
            Deploy::Later { what, why }
            | Deploy::Unlisted { what, why }
            | Deploy::StillListed { what, why }
            | Deploy::Unclear { what, why, .. } => {
                format!("{what} remains for now, because {why}")
            }
            Deploy::Told { what, why } => format!("{what} counts as deleted, because the user confirmed it; heimr cannot check this itself, because {why}"),
            Deploy::Unconfirmed { what, why, web } => {
                let names = [name];
                let command = command(&names, how, Some(web));
                format!("{what} remains for now, because {why}; `{command}` confirms one")
            }
            Deploy::Shared(other) if how.key_deleted => format!("counts as deleted, because the user confirmed it, and heimr did not check that itself; {other} uses the same one and loses its access with it"),
            Deploy::Shared(other) => format!("remains, because {other} uses the same one, so {name} can still read and write the repository"),
            Deploy::Together(other) => format!("is the same one as for {other}"),
            Deploy::Unnoted { other, .. } => format!("heimr noted none for {name}, whose last report is signed with the key of {other}; if both are one Mac, there is no other one"),
            Deploy::GoesOn(other) => {
                let both = command(&[name, other.name.as_str()], how, None);
                format!("remains, because {}; `{both}` removes both names together", other.uses())
            }
        })
    }
}

impl Name {
    fn uses(&self) -> String {
        let name = &self.name;
        match self.heard {
            true => format!("the same Mac also reports as {name} and uses it, so it can still read and write the repository"),
            false => format!("{name} is the same Mac, and no report shows whether it still has that name and uses the key to read and write the repository"),
        }
    }
}

struct Leaving<'a> {
    name: &'a str,
    trusted: Option<String>,
    known: bool,
    mine: bool,
    there: Result<There, String>,
    off: bool,
    heimr: Heimr,
    unread: Option<String>,
    called: Option<String>,
    answered: Option<String>,
    rollout: Option<String>,
    unfinished: bool,
    reports: Option<bool>,
    deploy: Deploy,
    offers: Vec<Deploy>,
    listing: Listing,
    earlier: Vec<String>,
    losing: Vec<String>,
    cut_off: Vec<Key>,
    strangers: Option<Strangers>,
    log: Option<PathBuf>,
    answers: bool,
}

impl Leaving<'_> {
    fn keys(&self) -> impl Iterator<Item = &Deploy> {
        std::iter::once(&self.deploy).chain(&self.offers)
    }

    fn waits_for_you(&self) -> bool {
        self.keys().any(|key| self.waits_for(key))
    }

    fn waits_for(&self, key: &Deploy) -> bool {
        match key {
            Deploy::ByHand { noted, no_host, .. } => *noted && (self.unfinished || !no_host),
            _ => false,
        }
    }

    fn leaves_no_key(&self, found: &[Leaving]) -> bool {
        self.keys().all(|key| match key {
            Deploy::Listed(..) | Deploy::Nothing => true,
            Deploy::Together(other) => {
                let gone = |l: &Leaving| matches!(l.deploy, Deploy::Listed(..) | Deploy::Nothing);
                found.iter().any(|l| l.name == *other && gone(l))
            }
            _ => false,
        })
    }

    fn keeps_its_key(&self, how: How) -> bool {
        how.delete_key || self.waits_for_you()
    }

    fn notes_wait_until(&self, how: How) -> Option<&'static str> {
        if self.keeps_its_key(how) {
            None
        } else if self.there.is_err() {
            Some("heimr can access the repository")
        } else {
            self.keys()
                .any(Deploy::stays_for_now)
                .then_some("the deploy key has been removed")
        }
    }

    fn trust_row(&self, how: How) -> Option<String> {
        let until = self.notes_wait_until(how);
        Some(match (&self.trusted, until) {
            (Some(print), None) => format!("reports signed with {print} no longer count"),
            (Some(print), Some(until)) => {
                format!("reports signed with {print} still count until {until}")
            }
            (None, _) if !self.known || self.unfinished => return None,
            (None, None) => "what this Mac noted about its reports is deleted".into(),
            (None, Some(until)) => {
                format!("what this Mac noted about its reports remains until {until}")
            }
        })
    }

    fn is_controlled(&self) -> bool {
        self.known || self.rollout.is_some() || self.there.as_ref().is_ok_and(|t| !t.is_empty())
    }
}

fn key_words(name: &str, key: Option<&Key>) -> String {
    let print = key.map(|k| format!(" with the fingerprint {}", remote::fingerprint(k)));
    let noted = key.map(|k| k.comment.clone());
    let title = noted.filter(|c| c.starts_with(&title_for("")));
    let title = title.unwrap_or_else(|| title_for(name));
    format!("{title:?}{}", print.unwrap_or_default())
}

fn by_hand(name: &str, key: Option<&Key>, why: String) -> Deploy {
    Deploy::ByHand {
        what: key_words(name, key),
        why,
        noted: key.is_some(),
        no_host: false,
    }
}

fn without_a_note(name: &str, of_use: bool) -> Deploy {
    let how = match of_use {
        true => format!(
            "; while {name} is still set up, `heimr fleet add {}` takes the note, and heimr can delete the key",
            quoted_names(&[name])
        ),
        false => String::new(),
    };
    by_hand(name, None, format!("{NOT_NOTED}{how}"))
}

struct Search<'a> {
    ctx: &'a Ctx<'a>,
    macs: Macs,
    going: &'a [&'a str],
    mine: &'a [&'a str],
    web: Option<&'a str>,
    how: How,
}

impl Search<'_> {
    fn other_names(&self, name: &str) -> Vec<(String, Standing)> {
        let mut others = self.macs.other_names(name);
        others.retain(|(other, _)| !self.going.contains(&other.as_str()));
        others
    }

    fn still_used_as(&self, name: &str) -> Option<Name> {
        let uses = |standing| matches!(standing, Standing::Uses | Standing::Unheard);
        let others = self.other_names(name).into_iter();
        let others = others.filter(|(_, standing)| uses(*standing));
        let mut others = others.map(|(name, standing)| Name {
            heard: standing == Standing::Uses,
            name,
        });
        others.next()
    }

    fn strangers(&self, name: &str) -> Option<Strangers> {
        let (print, mut names) = self.macs.strangers(name)?;
        names.retain(|other| !self.going.contains(&other.as_str()));
        (!names.is_empty()).then(|| Strangers {
            print: print.to_string(),
            names,
        })
    }

    fn standing_as(&self, name: &str, wanted: Standing) -> Vec<String> {
        let others = self.other_names(name).into_iter();
        let others = others.filter(|(_, standing)| *standing == wanted);
        others.map(|(name, _)| name).collect()
    }

    fn offers_of(&self, leaving: &Leaving) -> Vec<(Deploy, Listing)> {
        if matches!(leaving.deploy, Deploy::GoesOn(_)) {
            return Vec::new();
        }
        let main = self.mine.iter().filter_map(|name| self.key_of(name));
        let main: Vec<String> = main.map(|key| key.blob).collect();
        let mut offers = self.macs.offered_keys(leaving.name);
        offers.retain(|key| !main.contains(&key.blob));
        let look = |key: &Key| {
            let host = deploy_keys_at(self.ctx, self.web);
            self.at_its_host(leaving.name, Some(key), host)
        };
        offers.iter().map(look).collect()
    }

    fn key_of(&self, name: &str) -> Option<Key> {
        match self.how.delete_key {
            true => self.macs.own_deploy_key(name),
            false => self.macs.deploy_key(name),
        }
    }

    fn deploy_of(&self, name: &str) -> (Deploy, Listing) {
        if let Some(other) = self.macs.told_with(name, self.mine) {
            return (Deploy::Together(other.to_string()), Listing::Unknown);
        }
        let key = self.key_of(name);
        let host = deploy_keys_at(self.ctx, self.web);
        if host.is_none() && key.is_none() {
            return (Deploy::Nothing, Listing::Unknown);
        }
        let like = self.macs.sounds_like(name, self.mine);
        if let Some(other) = like.filter(|_| key.is_none()) {
            let unnoted = Deploy::Unnoted {
                what: key_words(name, None),
                other: other.to_string(),
            };
            return (unnoted, Listing::Unknown);
        }
        self.at_its_host(name, key.as_ref(), host)
    }

    fn at_its_host(
        &self,
        name: &str,
        key: Option<&Key>,
        host: Option<DeployKeys>,
    ) -> (Deploy, Listing) {
        let proves = host.as_ref().is_some_and(|keys| keys.unproven().is_some());
        let at_host = on_the_host(name, key, host);
        let listing = match at_host {
            Deploy::Listed(..) if proves => Listing::Listed,
            Deploy::Unlisted { .. } => Listing::Unlisted,
            _ => Listing::Unknown,
        };
        (self.weighed(name, key, at_host), listing)
    }

    fn weighed(&self, name: &str, key: Option<&Key>, mut at_host: Deploy) -> Deploy {
        if self.how.key_deleted {
            at_host = self.on_your_word(name, at_host);
        }
        if self.how.delete_key || matches!(at_host, Deploy::Nothing | Deploy::StillListed { .. }) {
            return at_host;
        }
        if let Some(other) = self.shared_with(name, key).into_iter().next() {
            return Deploy::Shared(other);
        }
        if let Some(why) = self.macs.missed() {
            let why = ui::foreign(why, FOREIGN_LINE);
            return Deploy::Later {
                what: key_words(name, key),
                why: format!(
                    "heimr cannot determine whether that Mac uses it under another name: {why}"
                ),
            };
        }
        if let Some(other) = self.still_used_as(name) {
            return Deploy::GoesOn(other);
        }
        let what = key_words(name, key);
        self.unclear(name, what).unwrap_or(at_host)
    }

    fn on_your_word(&self, name: &str, at_host: Deploy) -> Deploy {
        let Deploy::Listed(_, key) = at_host else {
            return at_host.on_your_word();
        };
        let shared = self.shared_with(name, Some(&key)).into_iter().next();
        let shared = shared.map(|other| format!(", and {other} uses the same one"));
        Deploy::StillListed {
            what: key_words(name, Some(&key)),
            why: format!("the Git host still lists it{}", shared.unwrap_or_default()),
        }
    }

    fn shared_with(&self, name: &str, key: Option<&Key>) -> Vec<String> {
        let others = key.map(|key| self.macs.shared_with(name, key));
        let others = others.into_iter().flatten();
        let others = others.filter(|other| !self.going.contains(other));
        others.map(String::from).collect()
    }

    fn losing(&self, leaving: &Leaving) -> Vec<String> {
        let name = leaving.name;
        let mut losing = Vec::new();
        for deploy in leaving.keys() {
            losing.extend(match deploy {
                Deploy::Listed(_, key) if self.how.delete_key => {
                    self.macs.lose_with(name, key, self.going)
                }
                Deploy::Shared(_) if self.how.key_deleted => {
                    self.shared_with(name, self.key_of(name).as_ref())
                }
                _ => Vec::new(),
            });
        }
        losing.sort();
        losing.dedup();
        losing
    }

    fn unclear(&self, name: &str, what: String) -> Option<Deploy> {
        let first = |wanted| self.standing_as(name, wanted).into_iter().next();
        if let Some(other) = first(Standing::Ahead) {
            let (who, at) = self.macs.ahead([name, &other])?;
            let both = command(&[name, &other], self.how, None);
            let cut = command(&[name], self.how.cut(), None);
            return Some(Deploy::Unclear {
                what,
                why: format!(
                    "the last report of {who} is dated {}, ahead of the clock of this Mac, so heimr cannot determine which of the names {name} and {other} that Mac uses now",
                    agent::local_time(at)
                ),
                way: format!("check the clocks of both Macs; `{both}` removes both names and the key, and `{cut}` deletes the key regardless of the reports"),
            });
        }
        let other = first(Standing::TwoMacs)?;
        let both = command(&[name, &other], self.how, None);
        Some(Deploy::Unclear {
            what,
            why: format!("{other} also signed a report with the key of {name} a short while ago, so two Macs seem to share one key"),
            way: format!(
                "if these are two Macs, {}, which gives it a new key; if it is one Mac, `{both}` removes both names and the key",
                new_key_for(&other)
            ),
        })
    }
}

pub(crate) fn new_key_for(other: &str) -> String {
    format!(
        "run `heimr agent uninstall` and `heimr remote off --forget-keys` on {other} and then `heimr fleet add {}` here",
        quoted_names(&[other])
    )
}

fn on_the_host(name: &str, key: Option<&Key>, host: Option<DeployKeys>) -> Deploy {
    let Some(key) = key else {
        let of_use = host.is_some_and(|keys| keys.reads() || keys.unconfirmed().is_some());
        return without_a_note(name, of_use);
    };
    let Some(keys) = host else {
        let why = "the address of the repository names no Git host heimr knows";
        return Deploy::ByHand {
            what: key_words(name, Some(key)),
            why: why.into(),
            noted: true,
            no_host: true,
        };
    };
    if !keys.reads() {
        let Some(open) = keys.unconfirmed() else {
            return by_hand(name, Some(key), keys.why_closed());
        };
        let web = open.web.map(|web| quoted(&web));
        return Deploy::Unconfirmed {
            what: key_words(name, Some(key)),
            why: format!(
                "heimr sends the token only over HTTPS and only to a web address that was confirmed for {}",
                open.servers
            ),
            web: web.unwrap_or_else(|| "<URL>".into()),
        };
    }
    match keys.find(key) {
        Ok(Some(found)) => Deploy::Listed(found, key.clone()),
        Ok(None) => keys
            .unproven()
            .map_or(Deploy::Nothing, |why| Deploy::Unlisted {
                what: key_words(name, Some(key)),
                why,
            }),
        Err(e) => {
            let why = ui::foreign(&format!("{e:#}"), FOREIGN_LINE);
            if e.is::<NoAnswer>() {
                return Deploy::Later {
                    what: key_words(name, Some(key)),
                    why: format!("the Git host gave no answer: {why}"),
                };
            }
            by_hand(name, Some(key), why)
        }
    }
}

fn answers(ctx: &Ctx, name: &str) -> bool {
    let Some(target) = ctx.config.ssh_for(name) else {
        return false;
    };
    check_target(&target).is_ok()
        && ctx
            .sys
            .run_timeout("ssh", &ssh_args(&target, "true"), PROBE_SECS)
            .is_ok_and(|o| o.ok())
}

fn find<'a>(ctx: &Ctx, name: &'a str) -> Result<Leaving<'a>> {
    let known = remote::knows_mac(ctx, name)?;
    let unfinished = known && !remote::load_fleet(ctx).controls(name);
    let mut there = leaving::look(ctx, name).map_err(|e| format!("{e:#}"));
    let reports = there.as_ref().ok().map(|there| there.report.is_some());
    if unfinished {
        there = Ok(There::default());
    }
    let rollout = match unfinished {
        true => None,
        false => waves::holds(ctx, name).unwrap_or_else(|e| {
            ui::warn(&format!("{e:#}"));
            None
        }),
    };
    let log = Some(log_path(ctx, name)).filter(|p| !unfinished && ctx.sys.exists(p));
    let mine = known || (there.is_ok() && Group::Machine.has(&ctx.config, name));
    Ok(Leaving {
        name,
        trusted: remote::load_fleet(ctx).trusted.remove(name),
        known,
        mine,
        there,
        off: false,
        heimr: Heimr::Unsaid,
        unread: None,
        called: None,
        answered: None,
        rollout,
        unfinished,
        reports,
        deploy: Deploy::Nothing,
        offers: Vec::new(),
        listing: Listing::Unknown,
        earlier: Vec::new(),
        losing: Vec::new(),
        cut_off: Vec::new(),
        strangers: None,
        log,
        answers: false,
    })
}

fn look_closer(
    ctx: &Ctx,
    found: &mut [Leaving],
    going: &[&str],
    (web, how): (Option<&str>, How),
) -> Result<()> {
    let macs = match how.delete_key {
        true => Macs::noted(ctx)?,
        false => Macs::look(ctx, going)?,
    };
    let mine: Vec<&str> = found.iter().filter(|l| l.mine).map(|l| l.name).collect();
    let search = Search {
        ctx,
        macs,
        going,
        mine: &mine,
        web,
        how,
    };
    for leaving in found.iter_mut().filter(|l| l.mine) {
        (leaving.deploy, leaving.listing) = search.deploy_of(leaving.name);
        if let (false, Deploy::ByHand { why, .. }) = (leaving.known, &mut leaving.deploy) {
            *why = "this Mac has no note of it".into();
        }
        for (deploy, listing) in search.offers_of(leaving) {
            leaving.offers.push(deploy);
            if leaving.listing != Listing::Listed && listing != Listing::Unknown {
                leaving.listing = listing;
            }
        }
        leaving.losing = search.losing(leaving);
        if how.delete_key || !leaving.losing.is_empty() {
            let offered = search.macs.offered_keys(leaving.name);
            let own = search.key_of(leaving.name).into_iter();
            leaving.cut_off = own.chain(offered).collect();
        }
        if leaving.unfinished {
            continue;
        }
        match leaving::last_report(ctx, leaving.name) {
            Ok(last) => {
                (leaving.off, leaving.heimr) = (last.stopped, last.heimr);
                leaving.answered = last.answers;
                leaving.called = last.called.filter(|name| !going.contains(&name.as_str()));
            }
            Err(e) => leaving.unread = Some(format!("{e:#}")),
        }
        if !matches!(leaving.deploy, Deploy::Together(_)) {
            leaving.earlier = search.standing_as(leaving.name, Standing::Earlier);
        }
        leaving.strangers = search.strangers(leaving.name);
        leaving.answers = answers(ctx, leaving.name);
    }
    Ok(())
}

impl Leaving<'_> {
    fn rows(&self, ctx: &Ctx, how: How) -> Vec<(String, String)> {
        let mut rows: Vec<(String, String)> = Vec::new();
        let mut row = |what: &str, text: String| rows.push((what.into(), text));
        if let Some(text) = self.trust_row(how) {
            row("trust", text);
        }
        if let Ok(there) = &self.there {
            if there.report.is_some() {
                let branch = remote::report_branch(self.name);
                row(
                    "report",
                    format!(
                        "the branch {branch} on {} is deleted",
                        remote::remote_name(ctx)
                    ),
                );
            }
            match &there.waits {
                Some((command, until)) => row(
                    "request",
                    format!(
                        "the {command} request, valid until {}, is deleted",
                        agent::local_time(*until)
                    ),
                ),
                None if there.request => row("request", "the last request is deleted".into()),
                None => {}
            }
        }
        if let Some(place) = &self.rollout {
            row("rollout", format!("it leaves {place}"));
        }
        for text in self.keys().filter_map(|key| key.fate(self.name, how)) {
            row("deploy key", text);
        }
        if self.unfinished {
            return rows;
        }
        if let Some(log) = &self.log {
            row(
                "log",
                format!("{} is moved to the Trash", ui::tilde(&ctx.home, log)),
            );
        }
        if power::knows_unlock_host(ctx, self.name).unwrap_or(false) {
            row(
                "unlock",
                "the host key for heimr fleet unlock is deleted".into(),
            );
        }
        rows
    }

    fn tell(&self, how: How) {
        if let Err(why) = &self.there {
            ui::warn(&format!(
                "heimr could not access the repository, so the report branch and requests of {} may remain: {why}",
                self.name
            ));
        }
        if !self.earlier.is_empty() {
            ui::note(&format!(
                "the same Mac was {} before, and that name is still there; `{}` ends it too",
                agent::listing(&self.earlier),
                command(&self.earlier, how, None)
            ));
        }
        if let Deploy::GoesOn(other) = &self.deploy {
            ui::note(&format!(
                "{} is the same Mac under another name, so its agent and remote control remain unchanged; if its reports are not trusted here yet, heimr fleet status names the command",
                other.name
            ));
            return;
        }
        if let Deploy::Unclear { way, .. } = &self.deploy {
            ui::warn(way);
        }
        for other in &self.losing {
            ui::warn(&format!(
                "the deploy key is also the one of {other}, which loses its access with it; {}, which gives it a new one",
                new_key_for(other)
            ));
        }
        if self.unfinished {
            return self.tell_what_stays();
        }
        self.tell_other_macs();
        if !self.mine || self.off || !self.known {
            return;
        }
        if let Some(why) = &self.unread {
            ui::warn(&leaving::unread(self.name, why));
            return;
        }
        ui::note(&format!(
            "{} has not reported that remote control is off there; {}",
            self.name,
            if self.answers {
                "it answers over SSH, so run heimr remote off on it first if no other Mac controls it, or its agent writes the report again"
            } else {
                "if it comes back, its agent writes its report again as long as its deploy key works"
            }
        ));
    }
}

impl Leaving<'_> {
    fn lost_to_all(&self) -> Vec<&'static str> {
        let there = self.there.as_ref().ok();
        let key = |key: &Deploy| matches!(key, Deploy::Listed(..) | Deploy::Told { .. });
        let goes = [
            (
                there.is_some_and(|t| t.report.is_some()),
                "the report branch",
            ),
            (there.is_some_and(|t| t.request), "the request"),
            (self.keys().any(key), "the deploy key"),
        ];
        let goes = goes.into_iter().filter(|(goes, _)| *goes);
        goes.map(|(_, what)| what).collect()
    }

    fn tell_other_macs(&self) {
        let name = self.name;
        if !self.known {
            ui::note(&format!(
                "this Mac does not control {name}; if a Mac still reports as {name}, its agent writes the report again"
            ));
        }
        let goes = self.lost_to_all();
        let listed = match goes.split_last() {
            _ if self.off => return,
            None => return,
            Some((last, [])) => last.to_string(),
            Some((last, others)) => format!("{} and {last}", others.join(", ")),
        };
        let from = self.there.as_ref().ok().and_then(|t| t.from.as_ref());
        let too = if self.known { " too" } else { "" };
        let who = match (from, &self.answered) {
            (Some(from), _) => format!(
                "the last request for {name} came from {from}; if {from} or another Mac controls {name}{too}, it"
            ),
            (None, Some(key)) => format!(
                "the last report of {name} answers a request signed with {key}, which is not the key this Mac signs with now; if another Mac controls {name}{too}, it"
            ),
            (None, None) => format!("if another Mac controls {name}{too}, it"),
        };
        let cut = match goes.contains(&"the deploy key") {
            true => format!(", and {name} can no longer fetch its requests from the repository"),
            false => String::new(),
        };
        let say = match (from, &self.answered) {
            (None, None) => ui::note,
            _ => ui::warn,
        };
        say(&format!("{who} loses {listed} as well{cut}"));
    }

    fn tell_what_stays(&self) {
        let name = self.name;
        ui::note(&format!(
            "the setup of {name} was never finished here, so this touches only the deploy key heimr offered for it; its section and its reports remain"
        ));
        let seen = match self.reports {
            Some(false) => return,
            Some(true) => format!("{name} writes reports into the repository"),
            None => format!("heimr could not look for reports of {name} in the repository"),
        };
        ui::warn(&format!(
            "{seen}; if another Mac controls it with this key, it loses its access"
        ));
    }
}

#[derive(Default)]
struct Rest {
    said: Vec<String>,
    again: Vec<String>,
    files: Vec<String>,
    web: Option<String>,
    listed: bool,
}

fn try_each(name: &str, steps: Vec<(&str, Result<()>)>) -> Vec<String> {
    let failed = steps
        .into_iter()
        .filter_map(|(what, done)| Some((what, done.err()?)));
    failed
        .map(|(what, e)| format!("{name}: {what} could not be removed: {e:#}"))
        .collect()
}

fn still_let_in(leaving: &Leaving, why: &str, noted: bool) -> anyhow::Error {
    let name = leaving.name;
    let there = match leaving.unfinished {
        true => "if it is there, ",
        false => "",
    };
    let kept = match noted {
        true => ", and heimr keeps its note of the key",
        false => "",
    };
    anyhow::anyhow!(
        "{why}; {there}{name} can read and write the repository until that key has been deleted{kept}"
    )
}

fn end_key(ctx: &Ctx, leaving: &Leaving, how: How, rest: &mut Rest) -> Vec<Step> {
    let name = leaving.name;
    let ends = leaving.keys().map(|key| end_one(ctx, leaving, key, how));
    let mut steps: Vec<_> = ends.flatten().collect();
    if steps.iter().all(|(_, done)| done.is_ok()) {
        let noted = |key| ("the deploy key", leaving::note_deleted_key(ctx, key));
        steps.extend(leaving.cut_off.iter().map(noted));
    }
    for earlier in &leaving.earlier {
        let noted = leaving::note_key_for(ctx, name, earlier);
        steps.push(("the note of the deploy key", noted));
    }
    for key in leaving.keys() {
        if let Deploy::Unconfirmed { web, .. } = key {
            rest.web = Some(web.clone());
        }
        rest.listed |= matches!(key, Deploy::StillListed { .. });
    }
    steps
}

type Step = (&'static str, Result<()>);

fn end_one(ctx: &Ctx, leaving: &Leaving, key: &Deploy, how: How) -> Option<Step> {
    let name = leaving.name;
    Some(match key {
        Deploy::Listed(found, key) => {
            let gone = deploy_keys(ctx).map_or(Ok(()), |keys| keys.delete(found, key));
            ("the deploy key", gone)
        }
        Deploy::GoesOn(other) => {
            let noted = leaving::note_key_for(ctx, name, &other.name)
                .and_then(|()| leaving::pass_offers_on(ctx, name, &other.name));
            ("the name noted for the deploy key", noted)
        }
        Deploy::Later { why, .. }
        | Deploy::Unlisted { why, .. }
        | Deploy::StillListed { why, .. }
        | Deploy::Unclear { why, .. }
        | Deploy::Unconfirmed { why, .. } => {
            ("the deploy key", Err(still_let_in(leaving, why, true)))
        }
        Deploy::ByHand { why, noted, .. } if leaving.keeps_its_key(how) => {
            ("the deploy key", Err(still_let_in(leaving, why, *noted)))
        }
        _ => return None,
    })
}

fn end_the_rest(ctx: &Ctx, leaving: &Leaving) -> Vec<Step> {
    let name = leaving.name;
    let mut steps = Vec::new();
    match &leaving.there {
        Ok(there) => {
            if there.request {
                steps.push(("the request", leaving::drop_request(ctx, name)));
            }
            if there.report.is_some() {
                steps.push(("the report branch", leaving::drop_report(ctx, name)));
            }
        }
        Err(why) => steps.push(("the report branch", Err(anyhow::anyhow!("{why}")))),
    }
    if leaving.rollout.is_some() {
        steps.push(("its place in the rollout", waves::take_out(ctx, name)));
    }
    if let Some(log) = &leaving.log {
        let gone = crate::trash::put(ctx, std::slice::from_ref(log));
        steps.push(("the log", gone));
    }
    let host = power::forget_unlock_host(ctx, name).map(|_| ());
    steps.push(("the host key for heimr fleet unlock", host));
    steps
}

fn carry(ctx: &Ctx, leaving: &Leaving, how: How, rest: &mut Rest) -> Result<()> {
    let name = leaving.name;
    let mut steps = end_key(ctx, leaving, how, rest);
    if !leaving.unfinished {
        steps.extend(end_the_rest(ctx, leaving));
    }
    let left = try_each(name, steps);
    if !left.is_empty() {
        rest.again.push(name.to_string());
        rest.said.extend(left);
        if leaving.unfinished {
            return Ok(());
        }
        if leaving.keeps_its_key(how) && leaving.mine {
            leaving::forget_all_but_the_key(ctx, name)?;
        } else if leaving.trusted.is_some() && leaving.notes_wait_until(how).is_none() {
            rest.said.push(format!(
                "{name}: its reports still count here until the rest has been removed"
            ));
        }
    } else if leaving.known {
        leaving::forget(ctx, name)?;
    }
    if !how.keep_section && !leaving.unfinished {
        let fresh = repo::reload(ctx)?;
        if let Section::Goes(plan) = section(&fresh, name)? {
            if plan.carry()? != 0 {
                rest.files.push(name.to_string());
            }
        }
    }
    Ok(())
}

fn refused(failure: ui::Failure) -> Result<Option<i32>> {
    ui::failure(&failure);
    Ok(Some(1))
}

fn not_controlled(ctx: &Ctx, leaving: &Leaving) -> Result<Option<i32>> {
    let name = leaving.name;
    if let Err(why) = &leaving.there {
        return refused(ui::Failure {
            what: format!("heimr cannot determine whether {name} is controlled from here"),
            why: vec![
                format!("this Mac knows nothing of it, and {why}"),
                "nothing was changed".into(),
            ],
            commands: vec!["heimr sync".into()],
        });
    }
    if !Group::Machine.has(&ctx.config, name) {
        return Err(names::unknown(&ctx.config, Group::Machine, name));
    }
    refused(ui::Failure {
        what: format!("This Mac does not control {name}"),
        why: vec![
            format!(
                "it is only a section in {CONFIG_FILE}, and there is no report or request of it"
            ),
            "nothing was changed".into(),
        ],
        commands: vec![format!("heimr machine remove {}", quoted_names(&[name]))],
    })
}

fn refusal(ctx: &Ctx, found: &[Leaving], how: How) -> Result<Option<i32>> {
    if let Some(leaving) = found.iter().find(|l| !l.is_controlled()) {
        return not_controlled(ctx, leaving);
    }
    if how.keep_section {
        return Ok(None);
    }
    let machines = &ctx.config.root.machine;
    let goes = |m: &String| found.iter().any(|l| l.name == m && !l.unfinished);
    if found.len() > 1 && !machines.is_empty() && machines.keys().all(goes) {
        return refused(ui::Failure {
            what: format!("These are all the Macs in {CONFIG_FILE}"),
            why: vec![
                "without any [machine] section, the shared part would apply to every Mac that has this repository".into(),
                "nothing was changed; --keep-section ends the control and leaves the sections".into(),
            ],
            commands: vec!["heimr machine add <name>".into()],
        });
    }
    Ok(None)
}

fn may_be_let_in(found: &[Leaving], leaving: &Leaving) -> bool {
    match &leaving.deploy {
        Deploy::Nothing => false,
        Deploy::Together(other) => {
            let mut told = found.iter().filter(|l| l.name == *other);
            told.any(|l| !matches!(l.deploy, Deploy::Nothing))
        }
        _ => true,
    }
}

type Open<'a> = Vec<(&'a str, &'a Strangers)>;

fn ways_on(ctx: &Ctx, open: &Open, going: &[&str], how: How) -> Vec<String> {
    let cut = command(going, how.cut(), None);
    let each = |(_, strangers): &(&str, &'_ Strangers)| strangers.names.len();
    if open.iter().map(each).sum::<usize>() > NAMED {
        return vec![cut];
    }
    let mut commands = Vec::new();
    let mut names: Vec<&str> = going.to_vec();
    for (_, strangers) in open {
        for other in &strangers.names {
            let trust = format!(
                "heimr fleet trust {} {}",
                quoted_names(&[other]),
                strangers.print
            );
            commands.push(trust);
            names.push(other);
        }
    }
    let known = |name: &&str| Group::Machine.has(&ctx.config, name);
    if !names[going.len()..].iter().all(known) {
        commands.insert(0, "heimr sync".into());
    }
    commands.extend([command(&names, how, None), cut]);
    commands
}

fn signs_elsewhere(ctx: &Ctx, found: &[Leaving], how: How) -> Result<Option<i32>> {
    let open = found.iter().filter(|leaving| may_be_let_in(found, leaving));
    let open = open.filter_map(|leaving| Some((leaving.name, leaving.strangers.as_ref()?)));
    let open: Open = open.collect();
    if open.is_empty() {
        return Ok(None);
    }
    let mut why: Vec<String> = open
        .iter()
        .map(|(name, strangers)| {
            format!(
                "reports signed with the key of {name}, {}, also came in as {}, and no record on this Mac shows that {name} uses another name",
                strangers.print,
                agent::listing(&strangers.names)
            )
        })
        .collect();
    why.push("if it is one of the user's own Macs under a new name, sync brings its section; compare the key with `heimr remote status` there and trust the new name, or remove the names together".into());
    let who: Vec<String> = open.iter().map(|(name, _)| name.to_string()).collect();
    let who = agent::listing(&who);
    why.push(format!("if {who} is to lose its access, --delete-key deletes its deploy key regardless of the reports"));
    why.push("nothing was changed".into());
    let going: Vec<&str> = found.iter().map(|leaving| leaving.name).collect();
    refused(ui::Failure {
        what: format!("heimr cannot determine whether {who} continues under another name"),
        why,
        commands: ways_on(ctx, &open, &going, how),
    })
}

fn has_a_new_name(ctx: &Ctx, found: &[Leaving], how: How) -> Result<Option<i32>> {
    let keeps = |deploy: &Deploy| match deploy {
        Deploy::Nothing | Deploy::Told { .. } | Deploy::Shared(_) | Deploy::GoesOn(_) => true,
        _ => how.delete_key,
    };
    let mut open = found.iter().filter(|leaving| !keeps(&leaving.deploy));
    let open = open.find_map(|leaving| Some((leaving.name, leaving.called.as_ref()?)));
    let Some((name, called)) = open else {
        return Ok(None);
    };
    let going: Vec<&str> = found.iter().map(|leaving| leaving.name).collect();
    let mut why = vec![
        format!("its last report shows that macOS calls it {called} now; it still uses its deploy key and waits until its section has been settled there"),
        format!("`heimr fleet status` names the command for that; if {name} is to lose its access, --delete-key deletes its deploy key regardless of the reports"),
        "nothing was changed".into(),
    ];
    let mut commands = vec![
        "heimr fleet status".into(),
        command(&going, how.cut(), None),
    ];
    if !Group::Machine.has(&ctx.config, called) {
        let header = Group::Machine.header(called);
        why.insert(
            1,
            format!("{CONFIG_FILE} here has no {header}; sync brings it if another Mac added it"),
        );
        commands.insert(0, "heimr sync".into());
    }
    refused(ui::Failure {
        what: format!("{name} has a new computer name and has not settled its section yet"),
        why,
        commands,
    })
}

fn show(ctx: &Ctx, found: &[Leaving], how: How) -> Result<Option<i32>> {
    for leaving in found {
        if found.len() > 1 {
            ui::heading(leaving.name);
        }
        ui::facts(&leaving.rows(ctx, how));
        if !how.keep_section && !leaving.unfinished {
            match section(ctx, leaving.name)? {
                Section::Nothing => {}
                Section::Refused(failure) => {
                    ui::blank();
                    return refused(failure);
                }
                Section::Goes(plan) => plan.show(),
            }
        }
        ui::blank();
        leaving.tell(how);
    }
    let goes = found.iter().filter(|leaving| !leaving.unfinished);
    let names: Vec<&str> = goes.map(|leaving| leaving.name).collect();
    if let Some(commit) = waves::open_without(ctx, &names).filter(|_| !how.keep_section) {
        ui::warn(&format!(
            "the rollout of commit {commit} is still open, and it cannot continue once this removal is pushed; finish it first, or --keep-section leaves the section in place"
        ));
    }
    Ok(None)
}

impl Leaving<'_> {
    fn tell_the_key(&self, key: &Deploy, how: How, (place, web): (&KeyPlace, Option<&str>)) {
        let name = self.name;
        let what = match key {
            Deploy::ByHand { what, .. }
            | Deploy::Unconfirmed { what, .. }
            | Deploy::Unlisted { what, .. } => what,
            Deploy::Later { what, .. } if how.delete_key => what,
            Deploy::Unnoted { what, other } => {
                return ui::note(&format!(
                    "if {name} is another Mac than {other}, delete its deploy key {}; its title is {what}, unless another was chosen",
                    place.words
                ));
            }
            Deploy::Told { .. } => {
                return ui::note(&format!(
                    "the deploy key of {name} counts as deleted, because the user confirmed it; if it is still there, that Mac can read and write the repository"
                ));
            }
            _ => return,
        };
        if !self.known && !how.delete_key {
            return tell_unknown_key(what, place);
        }
        let shared = match self.off || self.unfinished {
            true => "",
            false => "; if another Mac still controls it, leave the key",
        };
        let kept = self.keeps_its_key(how) || !matches!(key, Deploy::ByHand { .. });
        let say = if kept { ui::warn } else { ui::note };
        say(&format!(
            "delete the deploy key of {name} {}, or that Mac can still read and write the repository; its title is {what}, unless another was chosen{shared}",
            place.words
        ));
        place.tell_doubt();
        let last = command(&[name], how.plain(), web);
        let told = command(&[name], how.told(), None);
        let ends = match (self.unfinished, self.known) {
            (true, _) => "drops the note",
            (false, true) => "ends the control",
            (false, false) => "deletes the rest",
        };
        match key {
            Deploy::Unconfirmed { .. } | Deploy::Unlisted { .. } => ui::note(&format!(
                "if it is deleted by hand, heimr keeps its note of the key until a confirmed web address no longer lists it; `{told}` {ends} without that"
            )),
            Deploy::ByHand { no_host: true, .. } if self.unfinished => ui::note(&format!(
                "if it is deleted by hand, heimr cannot see that it has been removed; `{told}` drops its note of the key then"
            )),
            by_hand if self.waits_for(by_hand) => ui::note(&format!(
                "if it is deleted by hand, heimr keeps its note of the key until it can see that it has been removed; `{last}` checks again once gh or glab has a login or a token is set, and `{told}` {ends} without a check"
            )),
            Deploy::ByHand { .. } if how.delete_key => ui::note(&format!(
                "if it is deleted by hand, heimr cannot see that it has been removed; `{last}` {ends} then"
            )),
            _ => {}
        }
    }
}

impl Leaving<'_> {
    fn what_to_run(&self) -> String {
        let name = self.name;
        if !self.known {
            return format!("If no Mac controls {name} any more, run these two there:");
        }
        match (self.answers, self.off) {
            (true, true) => format!("{name} answers over SSH. Run this there:"),
            (false, true) => format!("If {name} is still in use, run this there:"),
            (true, false) => format!(
                "{name} answers over SSH. If no other Mac controls it, run these two there:"
            ),
            (false, false) => format!(
                "If {name} is still in use and no other Mac controls it, run these two there:"
            ),
        }
    }
}

fn tell_unknown_key(what: &str, place: &KeyPlace) {
    ui::note(&format!(
        "if no Mac uses the deploy key {what} any more, under this name or another, delete it {}",
        place.words
    ));
}

fn tell_the_rest(ctx: &Ctx, found: &[Leaving], how: How, web: Option<&str>) {
    let place = deploy_key_place_at(ctx, web);
    let web = web.map(quoted);
    for leaving in found {
        for key in leaving.keys() {
            leaving.tell_the_key(key, how, (&place, web.as_deref()));
        }
        if !leaving.known && !leaving.mine {
            tell_unknown_key(&key_words(leaving.name, None), &place);
        }
        if let Deploy::GoesOn(other) = &leaving.deploy {
            let command = command(&[&other.name], how, None);
            ui::hint(
                &command,
                "ends the control of that Mac under its other name",
            );
            continue;
        }
        if !leaving.mine || leaving.unfinished || ui::ui().quiet {
            continue;
        }
        ui::blank();
        ui::line(&leaving.what_to_run());
        if !leaving.off {
            ui::line("  heimr remote off");
        }
        if matches!(leaving.heimr, Heimr::Older(_)) {
            ui::line("  heimr agent uninstall");
            continue;
        }
        ui::line("  heimr uninstall");
        if leaving.heimr == Heimr::Unsaid {
            ui::line(&format!(
                "A heimr there that is older than {} does not support the second one; heimr agent uninstall removes its agent.",
                crate::projects::SINCE
            ));
        }
    }
}

fn wanted_names<'a>(ctx: &Ctx, names: &'a [String]) -> Result<Vec<&'a str>> {
    let mut out: Vec<&str> = Vec::new();
    for name in names {
        if *name == ctx.machine {
            return Err(ui::wrong_use(format!(
                "{name} is this Mac; heimr remote off ends its remote control, and heimr uninstall removes heimr from it"
            )));
        }
        let option = name.starts_with('-') && !remote::trusts(ctx, name)?;
        if let Some(why) = names::unusable(name).filter(|_| option) {
            return Err(ui::wrong_use(format!(
                "{name:?} does not work as the name of a machine; {why}"
            )));
        }
        if !out.contains(&name.as_str()) {
            out.push(name);
        }
    }
    Ok(out)
}

fn quoted(web: &str) -> String {
    ui::sanitize(&shell_quote(web)).to_string()
}

fn confirm_if_listed<'a>(
    ctx: &Ctx,
    found: &[Leaving],
    web: Option<&'a str>,
) -> Result<Option<&'a str>> {
    let any = |wanted| found.iter().any(|leaving| leaving.listing == wanted);
    if let Some(web) = web.filter(|_| any(Listing::Listed)) {
        setup::confirm_web(ctx, web)?;
        return Ok(None);
    }
    Ok(web.filter(|_| !any(Listing::Unlisted)))
}

fn ask_for_the_key(ctx: &Ctx, found: &mut [Leaving], web: Option<&str>) -> Result<()> {
    let open = found.iter_mut().filter(|l| l.waits_for_you());
    let open: Vec<&mut Leaving> = open.collect();
    if open.is_empty() || !ctx.sys.person(ctx.interactive) {
        return Ok(());
    }
    let names: Vec<String> = open.iter().map(|leaving| leaving.name.into()).collect();
    let keys = match open.iter().map(|l| l.keys().count()).sum::<usize>() {
        1 => "Is the deploy key",
        _ => "Are the deploy keys",
    };
    let question = format!(
        "{keys} of {} deleted {}? y yes, n no",
        agent::listing(&names),
        deploy_key_place_at(ctx, web).words
    );
    let answer = ctx.sys.ask(&question, "no")?;
    if answer.is_some_and(|answer| ui::is_yes(&answer)) {
        for leaving in open {
            for key in std::iter::once(&mut leaving.deploy).chain(&mut leaving.offers) {
                *key = std::mem::replace(key, Deploy::Nothing).on_your_word();
            }
        }
    }
    Ok(())
}

fn question(found: &[Leaving]) -> String {
    let named = |known: bool| {
        let those = found.iter().filter(|leaving| leaving.known == known);
        let names: Vec<&str> = those.map(|leaving| leaving.name).collect();
        names.join(", ")
    };
    let (ours, others) = (named(true), named(false));
    if found.iter().all(|leaving| leaving.unfinished) {
        return format!("Delete the deploy key heimr offered for {ours}?");
    }
    match (ours.is_empty(), others.is_empty()) {
        (_, true) => format!("End the control of {ours}?"),
        (true, _) => format!("Delete what the repository holds for {others}?"),
        _ => {
            format!("End the control of {ours} and delete what the repository holds for {others}?")
        }
    }
}

pub fn remove(ctx: &Ctx, remove: &Remove) -> Result<i32> {
    let how = How {
        keep_section: remove.keep_section,
        delete_key: remove.delete_key,
        key_deleted: remove.key_deleted,
    };
    let web = remove.web.map(setup::clean_web).transpose()?;
    let names = wanted_names(ctx, remove.names)?;
    let spinner = ui::Spinner::start("Looking for what heimr set up for it");
    let found: Result<Vec<Leaving>> = names.iter().map(|name| find(ctx, name)).collect();
    spinner.stop();
    let mut found = found?;
    if let Some(code) = refusal(ctx, &found, how)? {
        return Ok(code);
    }
    let spinner = ui::Spinner::start("Looking for its deploy key");
    let looked = look_closer(ctx, &mut found, &names, (web.as_deref(), how));
    spinner.stop();
    looked?;
    if let Some(code) = signs_elsewhere(ctx, &found, how)? {
        return Ok(code);
    }
    if let Some(code) = has_a_new_name(ctx, &found, how)? {
        return Ok(code);
    }
    if let Some(code) = show(ctx, &found, how)? {
        return Ok(code);
    }
    let command = command(&names, how, web.as_deref().map(quoted).as_deref());
    let question = question(&found);
    if !remove.yes && !crate::machines::agreed(ctx, &question, &command)? {
        return Ok(2);
    }
    let unproven = confirm_if_listed(ctx, &found, web.as_deref())?;
    if !remove.yes && !how.delete_key {
        ask_for_the_key(ctx, &mut found, unproven)?;
    }
    let mut rest = Rest {
        web: unproven.map(quoted),
        ..Rest::default()
    };
    for leaving in &found {
        carry(ctx, leaving, how, &mut rest)?;
    }
    rest.said.iter().for_each(|why| ui::warn(why));
    tell_the_rest(ctx, &found, how, unproven);
    if !how.keep_section && found.iter().any(|leaving| !leaving.unfinished) {
        crate::machines::saved(ctx, "publishes the removal");
    }
    Ok(finish(&found, &rest, how))
}

fn command<N: AsRef<str>>(names: &[N], how: How, web: Option<&str>) -> String {
    let keep = if how.keep_section {
        " --keep-section"
    } else {
        ""
    };
    let delete = if how.delete_key { " --delete-key" } else { "" };
    let deleted = if how.key_deleted {
        " --key-deleted"
    } else {
        ""
    };
    let web = web.map(|web| format!(" --web {web}")).unwrap_or_default();
    let options = format!("{keep}{delete}{deleted}{web}");
    named_command("heimr fleet remove", names, &options)
}

fn ended(done: &[&Leaving], found: &[Leaving]) -> String {
    let named = |wanted: &dyn Fn(&Leaving) -> bool| {
        let those = done.iter().filter(|leaving| wanted(leaving));
        let names: Vec<&str> = those.map(|leaving| leaving.name).collect();
        (!names.is_empty()).then(|| names.join(", "))
    };
    let said = [
        named(&|l| l.known && !l.unfinished)
            .map(|names| format!("This Mac no longer controls {names}")),
        named(&|l| !l.known)
            .map(|names| format!("Reports and requests of {names} have been removed")),
        named(&|l| l.unfinished && l.leaves_no_key(found))
            .map(|names| format!("No deploy key heimr offered for {names} is left")),
        named(&|l| l.unfinished && !l.leaves_no_key(found))
            .map(|names| format!("heimr no longer notes a deploy key for {names}")),
    ];
    let said: Vec<String> = said.into_iter().flatten().collect();
    said.join(". ")
}

fn finish(found: &[Leaving], rest: &Rest, how: How) -> i32 {
    if !rest.again.is_empty() {
        let how = if rest.listed { how.plain() } else { how };
        let again = command(&rest.again, how, rest.web.as_deref());
        ui::hint(&again, "tries the rest again");
        let done = found
            .iter()
            .filter(|l| !rest.again.iter().any(|a| a == l.name));
        let done: Vec<&Leaving> = done.collect();
        let over = match done.as_slice() {
            [] => String::new(),
            done => format!("{}. ", ended(done, found)),
        };
        let left = format!("{over}Something of {} is left.", rest.again.join(", "));
        ui::done(Mark::Warn, &left);
        return 1;
    }
    let said = ended(&found.iter().collect::<Vec<_>>(), found);
    if rest.files.is_empty() {
        ui::done(Mark::Ok, &format!("{said}."));
        return 0;
    }
    let files = rest.files.join(", ");
    ui::done(
        Mark::Warn,
        &format!("{said}, but the files of {files} remain in the repository."),
    );
    1
}
