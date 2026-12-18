use crate::areas::defaults::{section, try_read_domain};
use crate::ctx::Ctx;
use crate::plistutil::{self, canon};
use crate::system::System;
use crate::tomlutil::{self, Layer};
use crate::ui;
use anyhow::{bail, Result};
use plist::{Dictionary, Value};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type DomainKey = (String, bool);
pub type Snapshot = HashMap<DomainKey, Dictionary>;

pub const HOST_DOMAINS: &[&str] = &["NSGlobalDomain", "com.apple.controlcenter"];

pub const NOISE_DOMAINS: &[&str] = &[
    "ContextStoreAgent",
    "com.apple.knowledge-agent",
    "com.apple.calaccessd",
    "com.apple.TelephonyUtilities.sharePlayAppPolicies",
    "com.apple.spotlight*",
    "com.apple.Spotlight",
    "com.apple.assistant*",
    "com.apple.siri*",
    "com.apple.security*",
    "com.apple.CloudSubscriptionFeatures*",
    "com.apple.icloud*",
    "com.apple.bird",
    "com.apple.commcenter*",
    "com.apple.imessage*",
    "com.apple.identityservices*",
    "com.apple.ncprefs",
    "com.apple.notificationcenterui",
    "com.apple.xpc.activity2",
    "com.apple.news*",
    "com.apple.stocks*",
    "com.apple.weather*",
    "com.apple.suggestions*",
    "com.apple.parsecd",
    "com.apple.proactive*",
    "com.apple.coreservices.useractivityd*",
    "com.apple.sharingd",
    "com.apple.AppStore*",
    "com.apple.appstored",
    "com.apple.commerce",
    "com.apple.amsengagementd*",
    "com.apple.madrid",
    "com.apple.cloudd",
    "com.apple.CallHistorySyncHelper",
    "com.apple.gamed",
    "com.apple.studentd",
];

pub const NOISE_KEYS: &[&str] = &[
    "*Date*",
    "*Timestamp*",
    "NSWindow Frame*",
    "*LastUsed*",
    "*LastOpened*",
    "*LastRun*",
    "*LastSeen*",
    "*LastCheck*",
    "*Recent*",
    "*History*",
    "mod-count",
    "*UUID*",
    "NSNavLastRootDirectory",
    "NSNavPanel*",
    "*LastVersion*",
    "*lastVersion*",
    "*SeenVersion*",
    "*WhatsNew*",
    "*Token*",
];

pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub fn list_domains(sys: &dyn System) -> Result<Vec<String>> {
    let spinner = ui::Spinner::start("listing the preference domains");
    let out = sys.run_timeout("defaults", &["domains"], 60);
    spinner.stop();
    let out =
        out.map_err(|e| anyhow::anyhow!("{e:#}; pass --domain <name> to record one domain"))?;
    if !out.ok() {
        bail!("defaults domains failed: {}", out.stderr.trim());
    }
    Ok(out
        .stdout_str()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect())
}

pub fn snapshot(sys: &dyn System, keys: &[DomainKey]) -> Snapshot {
    let idx = AtomicUsize::new(0);
    let results: Mutex<Snapshot> = Mutex::new(HashMap::new());
    let workers = 8.min(keys.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = idx.fetch_add(1, Ordering::SeqCst);
                if i >= keys.len() {
                    break;
                }
                let (d, h) = &keys[i];
                if let Some(dict) = try_read_domain(sys, d, *h) {
                    results.lock().unwrap().insert((d.clone(), *h), dict);
                }
            });
        }
    });
    results.into_inner().unwrap()
}

#[derive(Debug, Clone)]
pub struct Change {
    pub domain: String,
    pub host: bool,
    pub key: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

pub fn diff_snapshots(before: &Snapshot, after: &Snapshot) -> Vec<Change> {
    let mut out = Vec::new();
    for (dk, b) in before {
        let Some(a) = after.get(dk) else {
            continue;
        };
        let mut keys: HashSet<&String> = b.keys().collect();
        keys.extend(a.keys());
        for k in keys {
            let (ov, nv) = (b.get(k), a.get(k));
            let same = match (ov, nv) {
                (Some(x), Some(y)) => canon(x) == canon(y),
                (None, None) => true,
                _ => false,
            };
            if !same {
                out.push(Change {
                    domain: dk.0.clone(),
                    host: dk.1,
                    key: k.clone(),
                    old: ov.cloned(),
                    new: nv.cloned(),
                });
            }
        }
    }
    out.sort_by(|x, y| (&x.domain, x.host, &x.key).cmp(&(&y.domain, y.host, &y.key)));
    out
}

pub fn is_noise(c: &Change, extra: &[String]) -> bool {
    NOISE_DOMAINS.iter().any(|p| glob_match(p, &c.domain))
        || NOISE_KEYS.iter().any(|p| glob_match(p, &c.key))
        || extra
            .iter()
            .any(|p| glob_match(p, &c.domain) || glob_match(p, &format!("{}/{}", c.domain, c.key)))
}

pub fn noise_names(
    changes: &[Change],
    baseline: &HashSet<(String, bool, String)>,
    extra: &[String],
) -> Vec<String> {
    let mut names: Vec<String> = changes
        .iter()
        .filter(|c| !baseline.contains(&(c.domain.clone(), c.host, c.key.clone())))
        .filter(|c| is_noise(c, extra))
        .map(|c| format!("{} {}", c.domain, c.key))
        .collect();
    if names.len() > 8 {
        let more = names.len() - 8;
        names.truncate(8);
        names.push(format!("and {more} more"));
    }
    names
}

pub fn filter_changes(
    changes: Vec<Change>,
    baseline: &HashSet<(String, bool, String)>,
    extra: &[String],
) -> (Vec<Change>, usize) {
    let before = changes.len();
    let kept: Vec<Change> = changes
        .into_iter()
        .filter(|c| {
            !baseline.contains(&(c.domain.clone(), c.host, c.key.clone())) && !is_noise(c, extra)
        })
        .collect();
    let filtered = before - kept.len();
    (kept, filtered)
}

fn show(v: &Option<Value>) -> String {
    match v {
        Some(v) => plistutil::short(v),
        None => String::new(),
    }
}

fn parse_selection(input: &str, n: usize) -> Vec<usize> {
    let s = input.trim().to_lowercase();
    if s == "all" || s == "a" {
        return (1..=n).collect();
    }
    if s.is_empty() || s == "none" || s == "n" {
        return vec![];
    }
    let mut out = Vec::new();
    for part in s.split(|c: char| c == ',' || c.is_whitespace()) {
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(a), Ok(b)) = (a.parse::<usize>(), b.parse::<usize>()) {
                let b = b.min(n);
                if a <= b {
                    out.extend(a..=b);
                }
            }
        } else if let Ok(i) = part.parse::<usize>() {
            out.push(i);
        }
    }
    out.retain(|i| *i >= 1 && *i <= n);
    out.sort();
    out.dedup();
    out
}

pub fn record(
    ctx: &Ctx,
    wait: Option<u64>,
    no_prompt: bool,
    only_domain: Option<&str>,
    to: Option<&str>,
) -> Result<i32> {
    let chosen = to.map(|l| ctx.capture_layer(l)).transpose()?;
    if wait.is_none() && !ctx.interactive {
        ui::failure(&needs_wait(only_domain, to, no_prompt));
        return Ok(2);
    }
    let keys = record_keys(ctx, only_domain)?;
    let (mut s2, baseline) = baseline(ctx, &keys);
    wait_for_change(wait)?;
    let s3 = second_snapshot(ctx, only_domain, &keys, &mut s2);
    let all = diff_snapshots(&s2, &s3);
    let hidden = noise_names(&all, &baseline, ctx.config.noise());
    let (changes, filtered) = filter_changes(all, &baseline, ctx.config.noise());
    let ignored = crate::output::n(filtered, "noisy key", "noisy keys");
    if !hidden.is_empty() {
        ui::note(&format!(
            "keys that usually change on their own are left out: {}; [settings] noise in {} decides which",
            hidden.join(", "),
            crate::ctx::CONFIG_FILE
        ));
    }
    if changes.is_empty() {
        if let Some(d) = only_domain.filter(|_| s3.values().all(Dictionary::is_empty)) {
            ui::note(&crate::edit::unknown_domain_note(ctx, d));
        }
        ui::done(
            ui::Mark::Skip,
            &format!("No changes found; {ignored} ignored."),
        );
        return Ok(0);
    }
    print_changes(&changes);
    ui::blank();
    ui::note(&format!("{ignored} ignored"));
    if no_prompt || !ctx.interactive {
        found_only(changes.len());
        return Ok(0);
    }
    ui::blank();
    let input = ui::ask(
        &format!("Track which? 1-{}, all or none", changes.len()),
        "none",
    )?
    .unwrap_or_default();
    let picked = parse_selection(&input, changes.len());
    if picked.is_empty() {
        ui::done(ui::Mark::Skip, "Nothing tracked.");
        return Ok(0);
    }
    track(ctx, &changes, &picked, chosen.as_ref())
}

fn needs_wait(only_domain: Option<&str>, to: Option<&str>, no_prompt: bool) -> ui::Failure {
    let mut again = vec!["heimr record".to_string()];
    if let Some(d) = only_domain {
        again.push(format!("--domain {}", crate::output::shell_quote(d)));
    }
    if let Some(t) = to {
        again.push(format!("--to {}", crate::output::shell_quote(t)));
    }
    if no_prompt {
        again.push("--no-prompt".to_string());
    }
    again.push("--wait 30".to_string());
    ui::Failure {
        what: "Nothing recorded".into(),
        why: vec![format!(
            "record waits for Return after the change and {}; with --wait it pauses for a given number of seconds instead",
            ui::no_question()
        )],
        commands: vec![again.join(" ")],
    }
}

fn second_snapshot(
    ctx: &Ctx,
    only_domain: Option<&str>,
    keys: &[DomainKey],
    first: &mut Snapshot,
) -> Snapshot {
    let fresh: Vec<DomainKey> = record_keys(ctx, only_domain)
        .unwrap_or_default()
        .into_iter()
        .filter(|k| !keys.contains(k))
        .collect();
    let mut later = keys.to_vec();
    later.extend(fresh.iter().cloned());
    let spinner = ui::Spinner::start("taking the second snapshot");
    let s3 = snapshot(ctx.sys, &later);
    spinner.stop();
    for k in fresh {
        first.entry(k).or_default();
    }
    s3
}

fn record_keys(ctx: &Ctx, only_domain: Option<&str>) -> Result<Vec<DomainKey>> {
    let mut keys: Vec<DomainKey> = match only_domain {
        Some(d) => vec![(d.to_string(), false), (d.to_string(), true)],
        None => {
            let mut v: Vec<DomainKey> = list_domains(ctx.sys)?
                .into_iter()
                .map(|d| (d, false))
                .collect();
            v.push(("NSGlobalDomain".into(), false));
            for h in HOST_DOMAINS {
                v.push((h.to_string(), true));
            }
            v
        }
    };
    keys.sort();
    keys.dedup();
    Ok(keys)
}

fn baseline(ctx: &Ctx, keys: &[DomainKey]) -> (Snapshot, HashSet<(String, bool, String)>) {
    let t0 = Instant::now();
    let spinner = ui::Spinner::start(&format!("taking a snapshot of {} domains", keys.len()));
    let s1 = snapshot(ctx.sys, keys);
    let took = t0.elapsed();
    std::thread::sleep(Duration::from_secs(2));
    let s2 = snapshot(ctx.sys, keys);
    spinner.stop();
    let baseline: HashSet<(String, bool, String)> = diff_snapshots(&s1, &s2)
        .into_iter()
        .map(|c| (c.domain, c.host, c.key))
        .collect();
    ui::mark(
        ui::Mark::Ok,
        &format!(
            "snapshot taken: {} domains in {:.1} s; ignoring {} that changed without any input",
            keys.len(),
            took.as_secs_f64(),
            crate::output::n(baseline.len(), "key", "keys")
        ),
    );
    (s2, baseline)
}

fn wait_for_change(wait: Option<u64>) -> Result<()> {
    match wait {
        Some(secs) => {
            let text = format!("change the setting now; recording again in {secs} s");
            let spinner = ui::Spinner::start(&text);
            if !ui::err().tty {
                ui::progress(&text);
            }
            std::thread::sleep(Duration::from_secs(secs));
            spinner.stop();
        }
        None => {
            ui::ask("Change the setting now, then press Return", "")?;
        }
    }
    Ok(())
}

fn print_changes(changes: &[Change]) {
    let arrow = if ui::out().utf8 { "→" } else { "->" };
    let mut lines = ui::Table::new(&["#", "domain", "key", "old", "", "new", "type"])
        .align(0, ui::Align::Right);
    for (i, c) in changes.iter().enumerate() {
        let ty = c
            .new
            .as_ref()
            .or(c.old.as_ref())
            .map(plistutil::type_name)
            .unwrap_or("?");
        lines.row(vec![
            (i + 1).to_string(),
            format!("{}{}", c.domain, if c.host { " (host)" } else { "" }),
            c.key.clone(),
            show(&c.old),
            arrow.into(),
            show(&c.new),
            ty.into(),
        ]);
    }
    ui::table(&lines);
}

fn found_only(count: usize) {
    ui::hints(&[
        (
            "heimr set <domain> <key> <value>".to_string(),
            "tracks one; --host for a host key".to_string(),
        ),
        (
            "heimr reset <domain> <key>".to_string(),
            "tracks a deleted one".to_string(),
        ),
        (
            "heimr record".to_string(),
            "in a terminal lets you pick from the list".to_string(),
        ),
    ]);
    ui::done(
        ui::Mark::Step,
        &format!("{} found.", crate::output::n(count, "change", "changes")),
    );
}

type Written = (String, String, bool, Option<Value>);

fn track(ctx: &Ctx, changes: &[Change], picked: &[usize], chosen: Option<&Layer>) -> Result<i32> {
    let mut doc = ctx.load_doc()?;
    let mut used: Vec<Layer> = Vec::new();
    let mut written: Vec<Written> = Vec::new();
    for i in picked {
        let c = &changes[i - 1];
        let layer = chosen
            .cloned()
            .unwrap_or_else(|| crate::edit::defining_layer(ctx, &doc, c.host, &c.domain, &c.key));
        if !used.contains(&layer) {
            used.push(layer.clone());
        }
        written.extend(track_change(ctx, &mut doc, &layer, c)?);
    }
    if written.is_empty() {
        ui::done(ui::Mark::Fail, "Nothing tracked; the notes above say why.");
        return Ok(1);
    }
    ctx.save_doc(&doc)?;
    let kept = decided_above(ctx, &doc, &written)?;
    ui::blank();
    if kept.is_empty() {
        ui::hint("heimr status defaults", "should now show them in sync");
    } else {
        ui::note(&format!(
            "a higher layer still decides for this Mac: {}; heimr status shows which",
            kept.join(", ")
        ));
    }
    let place = match used.as_slice() {
        [one] => format!("{} ({})", one.label(), ctx.scope(one)),
        many => many
            .iter()
            .map(|l| l.label())
            .collect::<Vec<_>>()
            .join(", "),
    };
    let left = picked.len() - written.len();
    if left > 0 {
        ui::done(
            ui::Mark::Warn,
            &format!(
                "Tracked {} in {place}; {} could not be tracked, the notes above say why.",
                crate::output::n(written.len(), "key", "keys"),
                crate::output::n(left, "change", "changes")
            ),
        );
        return Ok(1);
    }
    ui::done(
        ui::Mark::Ok,
        &format!(
            "Tracked {} in {place}.",
            crate::output::n(written.len(), "key", "keys")
        ),
    );
    Ok(0)
}

fn track_change(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    c: &Change,
) -> Result<Option<Written>> {
    let Some(v) = &c.new else {
        if c.host {
            ui::warn(&format!(
                "{} {}: removal of a host key is not supported yet",
                c.domain, c.key
            ));
            return Ok(None);
        }
        tomlutil::remove_default(doc, layer, "defaults", &c.domain, &c.key);
        tomlutil::push_reset(doc, layer, &c.domain, &c.key)?;
        return Ok(Some((c.domain.clone(), c.key.clone(), false, None)));
    };
    let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(v.clone())) else {
        ui::warn(&format!(
            "{} {}: {} values have no TOML form; track the whole domain with defaults_whole",
            c.domain,
            c.key,
            plistutil::type_name(v)
        ));
        return Ok(None);
    };
    tomlutil::set_default(
        doc,
        layer,
        tomlutil::DefaultsKey {
            section: section(c.host),
            domain: &c.domain,
            key: &c.key,
        },
        tv,
    )?;
    if !c.host {
        tomlutil::remove_reset(doc, layer, &c.domain, &c.key);
    }
    Ok(Some((
        c.domain.clone(),
        c.key.clone(),
        c.host,
        Some(ctx.contract_value(v.clone())),
    )))
}

fn decided_above(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    written: &[Written],
) -> Result<Vec<String>> {
    let here = crate::edit::desired_here(ctx, doc)?;
    Ok(written
        .iter()
        .filter(|(domain, key, host, value)| {
            let now = here
                .defaults
                .get(&(domain.clone(), *host))
                .and_then(|m| m.get(key))
                .and_then(plistutil::toml_to_plist);
            now.as_ref().map(canon) != value.as_ref().map(canon)
        })
        .map(|(domain, key, _, _)| format!("{domain} {key}"))
        .collect())
}
