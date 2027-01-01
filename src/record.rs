use crate::areas;
use crate::areas::defaults::{section, try_read_domain, valid_domain};
use crate::ctx::Ctx;
use crate::model::{EntryId, Val};
use crate::plistutil::{self, canon};
use crate::secrets::{self, veil::Veil};
use crate::state::State;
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

const LOOSE_NOISE_KEYS: &[&str] = &["*Date*", "*Recent*"];

const LARGEST_CHOICE: i64 = 1000;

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
    "*Timestamp*",
    "NSWindow Frame*",
    "*LastUsed*",
    "*LastOpened*",
    "*LastRun*",
    "*LastSeen*",
    "*LastCheck*",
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
    "NSStatusItem Preferred Position*",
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
    Ok(domain_names(&out.stdout_str()))
}

fn domain_names(listed: &str) -> Vec<String> {
    listed
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn host_domains(sys: &dyn System) -> Vec<String> {
    sys.run_timeout("defaults", &["-currentHost", "domains"], 60)
        .ok()
        .filter(|o| o.ok())
        .map(|o| domain_names(&o.stdout_str()))
        .unwrap_or_default()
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

impl Change {
    fn shown_domain(&self) -> String {
        format!("{}{}", self.domain, if self.host { " (host)" } else { "" })
    }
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

fn looks_chosen(c: &Change) -> bool {
    let chosen = |v: &Value| match v {
        Value::Boolean(_) => true,
        Value::Integer(i) => i
            .as_signed()
            .is_some_and(|n| (0..LARGEST_CHOICE).contains(&n)),
        _ => c.key.contains("DateFormat"),
    };
    [&c.old, &c.new].into_iter().flatten().all(chosen)
}

fn moves_on_its_own(c: &Change) -> bool {
    c.new
        .as_ref()
        .or(c.old.as_ref())
        .is_some_and(|v| crate::values::changes_on_its_own(&c.key, v))
}

pub fn is_noise(c: &Change, extra: &[String]) -> bool {
    NOISE_DOMAINS.iter().any(|p| glob_match(p, &c.domain))
        || NOISE_KEYS.iter().any(|p| glob_match(p, &c.key))
        || LOOSE_NOISE_KEYS.iter().any(|p| glob_match(p, &c.key)) && !looks_chosen(c)
        || moves_on_its_own(c)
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

fn show(veil: &Veil, v: &Option<Value>) -> String {
    match v {
        Some(v) => plistutil::short(&veil.value(v)),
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

fn tell_noise(ctx: &Ctx, all: &[Change], baseline: &HashSet<(String, bool, String)>) {
    let (always, others): (Vec<Change>, Vec<Change>) =
        all.iter().cloned().partition(|c| is_noise(c, &[]));
    let always = noise_names(&always, baseline, &[]);
    if !always.is_empty() {
        ui::note(&format!(
            "keys that usually change on their own are left out: {}; heimr set tracks one anyway",
            always.join(", ")
        ));
    }
    let listed = noise_names(&others, baseline, ctx.config.noise());
    if !listed.is_empty() {
        ui::note(&format!(
            "[settings] noise in {} leaves out: {}",
            crate::ctx::CONFIG_FILE,
            listed.join(", ")
        ));
    }
}

pub fn record(
    ctx: &Ctx,
    wait: Option<u64>,
    no_prompt: bool,
    only_domain: Option<&str>,
    to: Option<&str>,
) -> Result<i32> {
    let chosen = to.map(|l| ctx.capture_layer(l)).transpose()?;
    refuse_no_domain(only_domain)?;
    if wait.is_none() && !ctx.interactive {
        ui::failure(&needs_wait(only_domain, to, no_prompt));
        return Ok(2);
    }
    let keys = record_keys(ctx, only_domain)?;
    let (mut s2, baseline) = baseline(ctx, &keys);
    if let Some(code) = domain_unread(only_domain, &s2) {
        return Ok(code);
    }
    wait_for_change(wait)?;
    let s3 = second_snapshot(ctx, only_domain, &keys, &mut s2);
    if let Some(code) = domain_unread(only_domain, &s3) {
        return Ok(code);
    }
    let all = diff_snapshots(&s2, &s3);
    tell_noise(ctx, &all, &baseline);
    let (changes, filtered) = filter_changes(all, &baseline, ctx.config.noise());
    let ignored = crate::output::n(filtered, "noisy key", "noisy keys");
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
    print_changes(ctx, &changes);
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

fn refuse_no_domain(only_domain: Option<&str>) -> Result<()> {
    match only_domain.filter(|d| !valid_domain(d)) {
        Some(d) => Err(ui::wrong_use(format!(
            "{d:?} is not a preference domain (no paths, no leading -, ~ or .)"
        ))),
        None => Ok(()),
    }
}

fn domain_unread(only_domain: Option<&str>, seen: &Snapshot) -> Option<i32> {
    let domain = only_domain.filter(|d| !seen.contains_key(&(d.to_string(), false)))?;
    ui::done(
        ui::Mark::Fail,
        &format!(
            "{domain} could not be read, so heimr cannot see a change there; Full Disk Access for the terminal, in System Settings under Privacy & Security, opens domains macOS keeps closed."
        ),
    );
    Some(1)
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
            v.extend(HOST_DOMAINS.iter().map(|h| (h.to_string(), true)));
            v.extend(host_domains(ctx.sys).into_iter().map(|d| (d, true)));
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

fn print_changes(ctx: &Ctx, changes: &[Change]) {
    let veil = Veil::over(ctx);
    let arrow = if ui::out().utf8 { "→" } else { "->" };
    let mut lines = ui::Table::new(&["#", "domain", "key", "old", "", "new", "type"])
        .align(0, ui::Align::Right)
        .fit(5)
        .fit(3);
    for (i, c) in changes.iter().enumerate() {
        let ty = c
            .new
            .as_ref()
            .or(c.old.as_ref())
            .map(plistutil::type_name)
            .unwrap_or("?");
        lines.row(vec![
            (i + 1).to_string(),
            c.shown_domain(),
            c.key.clone(),
            show(&veil, &c.old),
            arrow.into(),
            show(&veil, &c.new),
            ty.into(),
        ]);
    }
    ui::table(&lines);
    for c in changes {
        let (Some(old), Some(new)) = (&c.old, &c.new) else {
            continue;
        };
        if let Some(n) = crate::agent::login_note(&canon(old), &canon(new)) {
            ui::note(&format!("{} {}: {n}", c.shown_domain(), c.key));
        }
    }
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
            "offers the list for selection in a terminal".to_string(),
        ),
    ]);
    ui::done(
        ui::Mark::Step,
        &format!("{} found.", crate::output::n(count, "change", "changes")),
    );
}

type Written = (String, String, bool, Option<Value>);

fn remember_tracked(
    ctx: &Ctx,
    doc: &toml_edit::DocumentMut,
    written: &[(Layer, Written)],
) -> Result<Vec<String>> {
    let here = crate::edit::desired_here(ctx, doc)?;
    let mut state = State::load_as_owner(ctx.sys, &ctx.state_path, ctx.reader(false))?;
    for (layer, w) in written {
        if ctx.rank(layer).is_none() || !decides(&here, w) {
            continue;
        }
        let (domain, key, host, value) = w.clone();
        let agreed = value.map_or(Val::Absent, |v| Val::Plist(ctx.expand_value(&key, v)));
        let id = EntryId::Default { host, domain, key };
        state.set(&id.key(), agreed.canon());
    }
    state.save(ctx.sys)?;
    Ok(decided_above(&here, written))
}

fn filled_in(ctx: &Ctx, c: &Change) -> Option<String> {
    let new = c.new.as_ref()?;
    let why = secrets::left_here(ctx, new, None)?;
    Some(format!("{} {} {why}", c.shown_domain(), c.key))
}

fn tell_what_decides(ctx: &Ctx, kept: &[String]) {
    if let Some(off) = crate::commands::switched_off(ctx, areas::AreaKind::Defaults) {
        ui::note(&off);
    } else if kept.is_empty() {
        ui::hint("heimr status defaults", "should now show them in sync");
    } else {
        ui::note(&format!(
            "a higher layer still decides for this Mac: {}; heimr status shows which",
            kept.join(", ")
        ));
    }
}

fn raise_for_tracked(
    doc: &mut toml_edit::DocumentMut,
    written: &[(Layer, Written)],
) -> Result<Option<String>> {
    let host_reset = |(_, (_, _, host, value)): &(Layer, Written)| *host && value.is_none();
    if written.iter().any(host_reset) && secrets::commands::raise_requires(doc)? {
        return Ok(Some(crate::edit::requires_note()));
    }
    let values = written.iter().filter_map(|(_, (.., value))| value.as_ref());
    secrets::commands::raise_for_values(doc, values)
}

fn track(ctx: &Ctx, changes: &[Change], picked: &[usize], chosen: Option<&Layer>) -> Result<i32> {
    let mut doc = ctx.load_doc()?;
    let mut used: Vec<Layer> = Vec::new();
    let mut written: Vec<(Layer, Written)> = Vec::new();
    let mut said: Vec<String> = Vec::new();
    for i in picked {
        let c = &changes[i - 1];
        if let Some(why) = filled_in(ctx, c).or_else(|| managed_elsewhere(ctx, c, chosen)) {
            if !said.contains(&why) {
                ui::note(&why);
                said.push(why);
            }
            continue;
        }
        let layer = chosen
            .cloned()
            .unwrap_or_else(|| crate::edit::defining_layer(ctx, &doc, c.host, &c.domain, &c.key));
        let Some(w) = track_change(ctx, &mut doc, &layer, c)? else {
            continue;
        };
        if !used.contains(&layer) {
            used.push(layer.clone());
        }
        written.push((layer, w));
    }
    if written.is_empty() {
        ui::done(
            ui::Mark::Fail,
            "Nothing tracked; the notes above show the reason.",
        );
        return Ok(1);
    }
    let raised = raise_for_tracked(&mut doc, &written)?;
    ctx.save_doc(&doc)?;
    raised.iter().for_each(|note| ui::note(note));
    let kept = remember_tracked(ctx, &doc, &written)?;
    ui::blank();
    tell_what_decides(ctx, &kept);
    let place = tracked_in(ctx, &used);
    let left = picked.len() - written.len();
    if left > 0 {
        ui::done(
            ui::Mark::Warn,
            &format!(
                "Tracked {} in {place}; {} could not be tracked, the notes above show the reason.",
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

fn tracked_in(ctx: &Ctx, used: &[Layer]) -> String {
    match used {
        [one] => format!("{} ({})", one.label(), ctx.scope(one)),
        many => many
            .iter()
            .map(|l| l.label())
            .collect::<Vec<_>>()
            .join(", "),
    }
}

fn managed_elsewhere(ctx: &Ctx, c: &Change, chosen: Option<&Layer>) -> Option<String> {
    if c.host {
        return None;
    }
    let global = matches!(
        c.domain.as_str(),
        "NSGlobalDomain" | ".GlobalPreferences" | "-g"
    );
    let friendly = crate::areas::appearance::KEYS
        .iter()
        .find(|(f, k)| global && *k == c.key && ctx.desired.appearance.contains_key(*f))
        .map(|(f, _)| *f);
    let app = ctx
        .desired
        .apps
        .values()
        .find(|a| a.domain == c.domain && a.values.contains_key(&c.key));
    let to = chosen
        .map(|l| format!(" --to {}", crate::output::shell_quote(&l.label())))
        .unwrap_or_default();
    if let Some((name, file)) = crate::edit::whole_file(ctx, &c.domain, chosen) {
        return Some(format!(
            "{name} is kept as a whole in {file}; `heimr capture defaults {}{to}` takes this Mac's values there",
            crate::output::shell_quote(name)
        ));
    }
    let (place, entry) = match (friendly, app) {
        (Some(f), _) => (format!("[appearance] as {f}"), format!("appearance {f}")),
        (None, Some(a)) => (
            format!("[apps.{}.values]", a.name),
            format!(
                "apps {}",
                crate::output::quoted_names(&[format!("{}/{}", a.name, c.key)])
            ),
        ),
        (None, None) => {
            let area = areas::area_writing(&ctx.desired, &c.domain, &c.key)?;
            (format!("[{area}]"), area.to_string())
        }
    };
    Some(format!(
        "{} {} is already managed in {place}; `heimr capture {entry}{to}` takes this Mac's value there",
        c.domain, c.key
    ))
}

fn track_change(
    ctx: &Ctx,
    doc: &mut toml_edit::DocumentMut,
    layer: &Layer,
    c: &Change,
) -> Result<Option<Written>> {
    let at = tomlutil::DefaultsKey {
        section: section(c.host),
        domain: &c.domain,
        key: &c.key,
    };
    let Some(v) = &c.new else {
        tomlutil::remove_default(doc, layer, at.section, &c.domain, &c.key);
        tomlutil::push_reset_of(doc, layer, at)?;
        return Ok(Some((c.domain.clone(), c.key.clone(), c.host, None)));
    };
    let Some(tv) = plistutil::plist_to_toml_edit(&ctx.contract_value(&c.key, v.clone())) else {
        ui::warn(&format!(
            "{} {} {}{}",
            c.shown_domain(),
            c.key,
            plistutil::unstorable(v),
            if c.host {
                ""
            } else {
                "; track the whole domain with defaults_whole"
            }
        ));
        return Ok(None);
    };
    tomlutil::set_default(doc, layer, at, tv)?;
    tomlutil::remove_reset_of(doc, layer, at);
    Ok(Some((
        c.domain.clone(),
        c.key.clone(),
        c.host,
        Some(ctx.contract_value(&c.key, v.clone())),
    )))
}

fn decides(here: &crate::config::Desired, (domain, key, host, value): &Written) -> bool {
    let now = here
        .defaults
        .get(&(domain.clone(), *host))
        .and_then(|m| m.get(key))
        .and_then(plistutil::toml_to_plist);
    let reset = || {
        here.resets(*host)
            .get(domain)
            .is_some_and(|keys| keys.contains(key))
    };
    now.as_ref().map(canon) == value.as_ref().map(canon) && (value.is_some() || reset())
}

fn decided_above(here: &crate::config::Desired, written: &[(Layer, Written)]) -> Vec<String> {
    written
        .iter()
        .filter(|(_, w)| !decides(here, w))
        .map(|(_, (domain, key, _, _))| format!("{domain} {key}"))
        .collect()
}
