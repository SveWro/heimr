use heimr::commands;
use heimr::commands::CaptureOptions;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::state::State;
use plist::{Dictionary, Value};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E3779B97F4A7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn chance(&mut self, p: u64) -> bool {
        self.next() % 100 < p
    }
}

const PROFILES: [&str; 3] = ["work", "dev", "home"];

const MACHINES: [&str; 4] = ["Air", "Pro", "Mini", "Studio"];

fn layer_def(rng: &mut Rng) -> (Option<i64>, Vec<&'static str>) {
    let v = if rng.chance(35) {
        Some(1 + rng.below(3) as i64)
    } else {
        None
    };
    let mut marks = Vec::new();
    if v.is_none() && rng.chance(18) {
        marks.push("k");
    }
    if rng.chance(15) {
        marks.push("-k");
    }
    (v, marks)
}

fn render(prefix: &str, def: &(Option<i64>, Vec<&'static str>), out: &mut String) {
    if let Some(v) = def.0 {
        let _ = writeln!(out, "\n[{prefix}defaults.\"dev.t\"]\nk = {v}");
    }
    if !def.1.is_empty() {
        let items: Vec<String> = def.1.iter().map(|m| format!("\"{m}\"")).collect();
        let _ = writeln!(
            out,
            "\n[{prefix}defaults_reset]\n\"dev.t\" = [{}]",
            items.join(", ")
        );
    }
}

fn gen(seed: u64) -> (String, Option<i64>, Option<String>) {
    let mut rng = Rng::new(seed);
    let mut out = String::new();
    let shared = layer_def(&mut rng);
    render("", &shared, &mut out);
    for p in PROFILES {
        let _ = writeln!(out, "\n[profile.{p}]");
        let d = layer_def(&mut rng);
        render(&format!("profile.{p}."), &d, &mut out);
    }
    let n = 3 + rng.below(2);
    let mut air_profiles = Vec::new();
    for m in &MACHINES[..n] {
        let mut ps: Vec<&str> = PROFILES
            .iter()
            .copied()
            .filter(|_| rng.chance(55))
            .collect();
        for i in (1..ps.len()).rev() {
            let j = rng.below(i + 1);
            ps.swap(i, j);
        }
        if !ps.is_empty() && rng.chance(10) {
            let d = ps[rng.below(ps.len())];
            ps.insert(rng.below(ps.len() + 1), d);
        }
        if *m == "Air" {
            air_profiles = ps.clone();
        }
        let items: Vec<String> = ps.iter().map(|p| format!("\"{p}\"")).collect();
        let _ = writeln!(out, "\n[machine.{m}]\nprofiles = [{}]", items.join(", "));
        let d = layer_def(&mut rng);
        render(&format!("machine.{m}."), &d, &mut out);
    }
    let mac = if rng.chance(20) {
        None
    } else {
        Some(1 + rng.below(4) as i64)
    };
    let mut chain = vec!["shared".to_string()];
    for (i, p) in air_profiles.iter().enumerate() {
        if !air_profiles[i + 1..].contains(p) {
            chain.push(format!("profile:{p}"));
        }
    }
    chain.push("machine:Air".into());
    let to = if rng.chance(25) {
        None
    } else {
        Some(chain[rng.below(chain.len())].clone())
    };
    (out, mac, to)
}

fn setup(config: &str, mac: Option<i64>) -> FakeSystem {
    let sys = FakeSystem::new("Air");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let mut d = Dictionary::new();
    if let Some(v) = mac {
        d.insert("k".into(), Value::Integer(v.into()));
    }
    sys.set_plist("defaults export dev.t -", &Value::Dictionary(d));
    sys
}

fn load<'a>(sys: &'a FakeSystem) -> Result<(Ctx<'a>, State), String> {
    let ctx = Ctx::load(
        sys,
        Some(PathBuf::from("/repo")),
        Some("Air".into()),
        Some(PathBuf::from("/state.json")),
    )
    .map_err(|e| format!("{e:#}"))?;
    let state = State::load(sys, &ctx.state_path).unwrap();
    Ok((ctx, state))
}

fn value_of(text: &str, m: &str) -> Option<String> {
    let c = heimr::config::Config::parse(text).ok()?;
    let d = c.desired_for(m).ok()?;
    heimr::areas::entry_value(
        &d,
        &heimr::model::EntryId::Default {
            host: false,
            domain: "dev.t".into(),
            key: "k".into(),
        },
    )
}

struct Captured {
    notes: String,
    after_text: String,
    state: Vec<u8>,
}

fn first_capture(config: &str, mac: Option<i64>, to: Option<&str>) -> Option<Captured> {
    if heimr::config::Config::parse(config)
        .map(|c| c.machine_names().iter().any(|m| c.desired_for(m).is_err()))
        .unwrap_or(true)
    {
        return None;
    }
    let sys = setup(config, mac);
    let (ctx, mut state) = load(&sys).ok()?;
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    for r in &rows {
        state.set(&r.entry.key(), r.entry.repo_canon());
    }
    state.save(&sys).unwrap();
    let (ctx, state) = load(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), Some("dev.t/k")).unwrap();
    let row = rows.iter().find(|r| r.entry.id == "dev.t/k")?;
    if row.status != Status::Capture {
        return None;
    }
    let target = to.map(|t| ctx.capture_layer(t).unwrap());
    let mut doc = ctx.load_doc().unwrap();
    let area = heimr::areas::all()
        .into_iter()
        .find(|a| a.kind() == heimr::areas::AreaKind::Defaults)
        .unwrap();
    let done = area
        .capture(&ctx, &mut doc, &[&row.entry], target.as_ref())
        .unwrap();
    let mut d2 = doc.clone();
    heimr::tomlutil::keep_layer_headers(&mut d2);
    Some(Captured {
        notes: done.notes.join("\n"),
        after_text: d2.to_string(),
        state: sys.file(Path::new("/state.json")).unwrap(),
    })
}

fn refusal(config: &str, mac: Option<i64>, to: Option<&str>, saved: &[u8]) -> Option<String> {
    let sys = setup(config, mac);
    sys.add_file(Path::new("/state.json"), saved);
    let (ctx, mut state) = load(&sys).unwrap();
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default().to(to).yes(true),
    );
    res.err().map(|e| format!("{e:#}"))
}

fn air_gets(after_air: &Option<String>, mac: Option<i64>) -> bool {
    let captured = mac.map(|v| format!("{v}"));
    match (after_air, &captured) {
        (Some(a), Some(c)) => a == c,
        (a, None) => a.is_none() || a.as_deref() == Some(heimr::areas::ABSENT),
        _ => false,
    }
}

fn problems_of(
    notes: &str,
    before_air: &Option<String>,
    after_air: &Option<String>,
    air_gets_mac: bool,
) -> Vec<&'static str> {
    let mut problems = Vec::new();
    if notes.contains("on this Mac; removing it there") && air_gets_mac {
        problems
            .push("shows a kept layer still wins on this Mac, but Air receives the Mac's value");
    }
    if notes.contains("it does not change what this Mac receives") && !air_gets_mac {
        problems.push("shows the kept layer does not change what this Mac receives, but Air does not receive the Mac's value");
    }
    if notes.contains("so this Mac keeps its value")
        && before_air != after_air
        && !(std::env::var("NOTE_SKIP_KNOWN").is_ok() && air_gets_mac)
    {
        problems.push("shows this Mac keeps its value, but Air's value changed");
    }
    if notes.contains("applies on this Mac") && !air_gets_mac {
        problems.push(
            "shows the value from the target applies on this Mac, but Air does not receive it",
        );
    }
    if !notes.contains("still win")
        && !notes.contains("keeps its value")
        && !notes.contains("keep its value")
        && !air_gets_mac
    {
        problems.push("no note shows that Air remains out of sync");
    }
    problems
}

#[test]
fn notes_match_what_happens() {
    let cases: u64 = std::env::var("NOTE_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(if cfg!(debug_assertions) { 1000 } else { 4000 });
    let base: u64 = std::env::var("NOTE_BASE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mut bad = Vec::new();
    let mut ran = 0;
    let mut tally = std::collections::BTreeMap::<String, usize>::new();
    for seed in base..base + cases {
        let (config, mac, to) = gen(seed);
        let Some(c) = first_capture(&config, mac, to.as_deref()) else {
            continue;
        };
        if let Some(e) = refusal(&config, mac, to.as_deref(), &c.state) {
            *tally.entry("refused".into()).or_default() += 1;
            if std::env::var("NOTE_SHOW_REFUSALS").is_ok() {
                eprintln!("REFUSED seed {seed} mac {mac:?} to {to:?}: {e}\n{config}\n");
            }
            continue;
        }
        ran += 1;
        let before_air = value_of(&config, "Air");
        let after_air = value_of(&c.after_text, "Air");
        let problems = problems_of(&c.notes, &before_air, &after_air, air_gets(&after_air, mac));
        for p in &problems {
            *tally.entry(p.to_string()).or_default() += 1;
        }
        if !problems.is_empty() && bad.len() < 6 {
            bad.push(format!("seed {seed} mac {mac:?} to {to:?}: {problems:?}\nAir before {before_air:?} after {after_air:?}\nnotes:\n{}\n--- config ---\n{config}\n--- after ---\n{}", c.notes, c.after_text));
        }
    }
    eprintln!("ran {ran}, tally {tally:?}");
    assert!(bad.is_empty(), "{}", bad.join("\n=========\n"));
}
