use crate::support::{committed, dict, int, load_as, setup_as, text};
use heimr::areas::files::{sha256, Files};
use heimr::areas::packages::{PackageKind, Packages};
use heimr::areas::{self, Area, AreaKind};
use heimr::commands::CaptureOptions;
use heimr::config::Config;
use heimr::fake::FakeSystem;
use heimr::model::{Entry, EntryId, Status, Val};
use heimr::tomlutil::{self, Layer};
use heimr::{commands, layers};
use plist::{Dictionary, Value};
use std::fmt::Write as _;
use std::path::Path;
use toml_edit::{DocumentMut, TableLike};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn profile(p: &str) -> Layer {
    Layer::Profile(p.to_string())
}

fn machine(m: &str) -> Layer {
    Layer::Machine(m.to_string())
}

fn app_value(sys: &FakeSystem, m: &str, key: &str) -> Option<String> {
    let c = Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap();
    d.apps
        .get("Stats")
        .and_then(|a| a.values.get(key))
        .map(|v| v.to_string())
}

const REPEATED: &str = "[machine.Air]\nprofiles = [\"q\", \"p\", \"q\"]\n\n[machine.Pro]\nprofiles = [\"p\"]\n\n[machine.Mini]\nprofiles = [\"q\"]\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\n\n[profile.p.apps.Stats.values]\nk = 1\n\n[profile.q.apps.Stats.values]\nk = 2\n";

#[test]
fn a_repeated_profile_counts_at_its_last_position() {
    assert_eq!(
        layers::chain(&names(&["q", "p", "q"]), "Air"),
        vec![Layer::Shared, profile("p"), profile("q"), machine("Air")]
    );
    assert_eq!(
        layers::chain(&[], "Air"),
        vec![Layer::Shared, machine("Air")]
    );
}

#[test]
fn above_below_and_through_split_the_chain_at_a_layer() {
    let chain = layers::chain(&names(&["p", "q"]), "Air");
    assert_eq!(layers::rank(&chain, &profile("q")), Some(2));
    assert_eq!(
        layers::above(&chain, &profile("p")),
        vec![profile("q"), machine("Air")]
    );
    assert_eq!(
        layers::below(&chain, &profile("q")),
        vec![Layer::Shared, profile("p")]
    );
    assert_eq!(
        layers::through(&chain, &profile("p")),
        Some(vec![Layer::Shared, profile("p")])
    );
    assert_eq!(layers::above(&chain, &machine("Air")), Vec::<Layer>::new());
    assert_eq!(layers::below(&chain, &Layer::Shared), Vec::<Layer>::new());
}

#[test]
fn a_layer_outside_the_chain_has_nothing_above_or_below_it() {
    let chain = layers::chain(&names(&["p"]), "Air");
    let outside = profile("other");
    assert_eq!(layers::rank(&chain, &outside), None);
    assert!(layers::above(&chain, &outside).is_empty());
    assert!(layers::below(&chain, &outside).is_empty());
    assert_eq!(layers::through(&chain, &outside), None);
    assert!(layers::above(&chain, &machine("Pro")).is_empty());
}

#[test]
fn every_mac_reads_the_same_chain_from_the_config_and_its_own_context() {
    let sys = setup_as("Air", REPEATED);
    let config = Config::parse(REPEATED).unwrap();
    for m in ["Air", "Pro", "Mini"] {
        let (ctx, _) = load_as(&sys, m);
        assert_eq!(ctx.chain(), config.chain_for(m), "{m}");
        let along = config.desired_along(m, &ctx.chain()).unwrap();
        let whole = config.desired_for(m).unwrap();
        assert_eq!(format!("{along:?}"), format!("{whole:?}"), "{m}");
    }
    assert_eq!(
        config.chain_for("Unlisted"),
        vec![Layer::Shared, machine("Unlisted")]
    );
    let lone = config.desired_for("Unlisted").unwrap();
    assert!(lone.apps.get("Stats").unwrap().values.is_empty());
    assert_eq!(app_value(&sys, "Air", "k").as_deref(), Some("2"));
    assert_eq!(app_value(&sys, "Pro", "k").as_deref(), Some("1"));
    assert_eq!(app_value(&sys, "Mini", "k").as_deref(), Some("2"));
}

#[test]
fn the_other_macs_are_every_listed_mac_but_this_one() {
    let sys = setup_as("Air", REPEATED);
    let (ctx, _) = load_as(&sys, "Air");
    assert_eq!(ctx.other_machines(), names(&["Mini", "Pro"]));
    let (ctx, _) = load_as(&sys, "Pro");
    assert_eq!(ctx.other_machines(), names(&["Air", "Mini"]));
}

#[test]
fn a_missing_profile_section_is_named_with_the_mac_that_uses_it() {
    let config = Config::parse("[machine.Air]\nprofiles = [\"gone\"]\n").unwrap();
    let err = format!("{:#}", config.desired_for("Air").unwrap_err());
    assert!(
        err.contains("machine Air uses the profile \"gone\", which has no [profile.gone] section"),
        "{err}"
    );
}

#[test]
fn a_capture_into_a_profile_this_mac_repeats_lets_the_macs_that_follow_it_change() {
    let sys = setup_as("Air", REPEATED);
    sys.set_plist(
        "defaults export eu.exelban.Stats -",
        &Value::Dictionary(Dictionary::new()),
    );
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("apps/Stats/k", "i:2".into());
    state.save(&sys).unwrap();
    drop(ctx);
    let (ctx, mut state) = load_as(&sys, "Air");
    let res = commands::capture_to(
        &ctx,
        &mut state,
        Some("apps"),
        None,
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:p"))
            .yes(true),
    )
    .map_err(|e| format!("{e:#}"));
    assert_eq!(res, Ok(0), "{}", text(&sys));
    assert_eq!(app_value(&sys, "Pro", "k"), None, "{}", text(&sys));
    assert_eq!(
        app_value(&sys, "Mini", "k").as_deref(),
        Some("2"),
        "{}",
        text(&sys)
    );
    assert_eq!(
        app_value(&sys, "Air", "k").as_deref(),
        Some("2"),
        "{}",
        text(&sys)
    );
}

#[test]
fn the_topmost_layer_that_defines_an_entry_decides() {
    let chain = layers::chain(&names(&["p", "q"]), "Air");
    let set = [Layer::Shared, profile("p")];
    assert_eq!(
        layers::deciding(&chain, &|l| set.contains(l)),
        Some(profile("p"))
    );
    assert_eq!(
        layers::deciding(&chain, &|l| *l == Layer::Shared),
        Some(Layer::Shared)
    );
    assert_eq!(layers::deciding(&chain, &|_| false), None);
    assert_eq!(layers::deciding(&[], &|_| true), None);
}

type Values = Vec<(Layer, &'static str)>;

fn resolver(
    chains: Vec<Vec<Layer>>,
    values: Values,
) -> impl Fn(&[Layer]) -> Option<Vec<Option<String>>> {
    move |stripped: &[Layer]| {
        Some(
            chains
                .iter()
                .map(|c| {
                    c.iter()
                        .rev()
                        .filter(|l| !stripped.contains(l))
                        .find_map(|l| {
                            values
                                .iter()
                                .find(|(k, _)| k == l)
                                .map(|(_, v)| v.to_string())
                        })
                })
                .collect(),
        )
    }
}

fn labels(list: &[Layer]) -> Vec<String> {
    list.iter().map(Layer::label).collect()
}

#[test]
fn nothing_to_clear_gives_an_empty_result() {
    let resolve = |_: &[Layer]| -> Option<Vec<Option<String>>> { panic!("asked") };
    let (gone, c) = layers::clear(&[], &[("Pro".into(), true)], &resolve);
    assert!(gone.is_empty());
    assert!(c.gone.is_empty() && c.kept.is_empty() && c.shielded.is_empty());
    assert!(c.follow.is_empty() && !c.decides);
}

#[test]
fn an_override_no_other_mac_reads_is_cleared() {
    let air = layers::chain(&[], "Air");
    let pro = layers::chain(&[], "Pro");
    let resolve = resolver(
        vec![air, pro],
        vec![(Layer::Shared, "c"), (machine("Air"), "a")],
    );
    let (gone, c) = layers::clear(&[machine("Air")], &[("Pro".into(), true)], &resolve);
    assert_eq!(gone, vec![machine("Air")]);
    assert_eq!(c.gone, vec!["machine:Air"]);
    assert!(c.kept.is_empty() && c.shielded.is_empty() && c.follow.is_empty());
    assert!(!c.decides);
}

#[test]
fn a_mac_that_reads_the_target_follows_when_an_override_above_it_goes() {
    let air = layers::chain(&names(&["t", "p"]), "Air");
    let pro = layers::chain(&names(&["t", "p"]), "Pro");
    let resolve = resolver(
        vec![air, pro],
        vec![(profile("t"), "c"), (profile("p"), "x")],
    );
    let (gone, c) = layers::clear(&[profile("p")], &[("Pro".into(), true)], &resolve);
    assert_eq!(gone, vec![profile("p")]);
    assert_eq!(c.follow, vec!["Pro"]);
    assert!(c.kept.is_empty() && !c.decides);
}

#[test]
fn an_override_a_mac_outside_the_target_reads_stays_and_still_decides() {
    let air = layers::chain(&names(&["t", "p"]), "Air");
    let pro = layers::chain(&names(&["t"]), "Pro");
    let mini = layers::chain(&names(&["p"]), "Mini");
    let resolve = resolver(
        vec![air, pro, mini],
        vec![(profile("t"), "c"), (profile("p"), "x")],
    );
    let others = [("Pro".to_string(), true), ("Mini".to_string(), false)];
    let (gone, c) = layers::clear(&[profile("p")], &others, &resolve);
    assert!(gone.is_empty());
    assert_eq!(c.kept, vec!["profile:p"]);
    assert!(c.shielded.is_empty() && c.follow.is_empty());
    assert!(c.decides);
}

#[test]
fn a_layer_above_one_that_stays_is_shielded_unless_this_mac_still_lands() {
    let air = layers::chain(&names(&["t", "p", "q"]), "Air");
    let mini = layers::chain(&names(&["p"]), "Mini");
    let others = [("Mini".to_string(), false)];
    let candidates = [profile("p"), profile("q")];
    let resolve = resolver(
        vec![air.clone(), mini.clone()],
        vec![
            (profile("t"), "c"),
            (profile("p"), "x"),
            (profile("q"), "y"),
        ],
    );
    let (gone, c) = layers::clear(&candidates, &others, &resolve);
    assert!(gone.is_empty());
    assert_eq!(c.kept, vec!["profile:p"]);
    assert_eq!(c.shielded, vec!["profile:q"]);
    assert!(c.decides);
    let resolve = resolver(
        vec![air, mini],
        vec![
            (profile("t"), "c"),
            (profile("p"), "c"),
            (profile("q"), "y"),
        ],
    );
    let (gone, c) = layers::clear(&candidates, &others, &resolve);
    assert_eq!(gone, vec![profile("q")]);
    assert_eq!(c.kept, vec!["profile:p"]);
    assert!(c.shielded.is_empty());
    assert!(!c.decides);
}

#[test]
fn a_layer_that_had_to_stay_goes_once_a_layer_above_it_is_gone() {
    let air = layers::chain(&names(&["t", "a", "b"]), "Air");
    let mac = layers::chain(&names(&["t", "b", "a"]), "Mac");
    let resolve = resolver(
        vec![air, mac],
        vec![
            (profile("t"), "c"),
            (profile("a"), "c"),
            (profile("b"), "y"),
        ],
    );
    let candidates = [profile("a"), profile("b")];
    let (gone, c) = layers::clear(&candidates, &[("Mac".into(), true)], &resolve);
    assert_eq!(labels(&gone), vec!["profile:b", "profile:a"]);
    assert_eq!(c.gone, vec!["profile:a", "profile:b"]);
    assert!(c.kept.is_empty() && c.shielded.is_empty() && c.follow.is_empty());
    assert!(!c.decides);
}

#[test]
fn a_mac_that_ends_with_the_captured_value_from_another_layer_follows() {
    let air = layers::chain(&names(&["l"]), "Air");
    let pro = layers::chain(&names(&["k", "l"]), "Pro");
    let resolve = resolver(
        vec![air, pro],
        vec![
            (Layer::Shared, "c"),
            (profile("k"), "c"),
            (profile("l"), "x"),
        ],
    );
    let (gone, c) = layers::clear(&[profile("l")], &[("Pro".into(), true)], &resolve);
    assert_eq!(gone, vec![profile("l")]);
    assert_eq!(c.follow, vec!["Pro"]);
    let (gone, c) = layers::clear(&[profile("l")], &[("Pro".into(), false)], &resolve);
    assert!(gone.is_empty());
    assert_eq!(c.kept, vec!["profile:l"]);
}

#[test]
fn nothing_is_cleared_when_the_values_cannot_be_worked_out() {
    let resolve = |_: &[Layer]| -> Option<Vec<Option<String>>> { None };
    let candidates = [profile("p"), machine("Air")];
    let (gone, c) = layers::clear(&candidates, &[("Pro".into(), true)], &resolve);
    assert!(gone.is_empty());
    assert_eq!(c.kept, vec!["profile:p", "machine:Air"]);
    assert!(c.shielded.is_empty() && c.follow.is_empty() && !c.decides);
}

const COPIES: &str = "[machine.Air]\nprofiles = [\"l\"]\n\n[machine.Pro]\nprofiles = [\"k\", \"l\"]\n\n[profile.k]\n\n[profile.l]\n";

#[test]
fn a_copy_above_the_target_goes_when_the_other_mac_then_reads_the_captured_content() {
    let sys = setup_as("Air", COPIES);
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_file(Path::new("/repo/files/profiles/k/app.toml"), b"mine\n");
    sys.add_file(Path::new("/repo/files/profiles/l/app.toml"), b"l\n");
    sys.add_file(Path::new("/Users/test/app.toml"), b"mine\n");
    let copies = ["home", "profiles/k", "profiles/l"];
    committed(&sys, &copies.map(|c| format!("files/{c}/app.toml")));
    let (_, mut state) = load_as(&sys, "Air");
    state.set("files/app.toml", format!("sha256:{}", sha256(b"l\n")));
    state.save(&sys).unwrap();
    let (ctx, mut state) = load_as(&sys, "Air");
    let code = commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some("shared")).yes(true),
    )
    .unwrap();
    assert_eq!(code, 0);
    let text = |rel: &str| sys.file_text(&Path::new("/repo/files").join(rel));
    assert_eq!(text("home/app.toml").as_deref(), Some("mine\n"));
    assert_eq!(text("profiles/l/app.toml"), None);
    assert_eq!(text("profiles/k/app.toml").as_deref(), Some("mine\n"));
    let (ctx, state) = load_as(&sys, "Air");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let statuses: Vec<Status> = rows.iter().map(|r| r.status).collect();
    assert_eq!(statuses, vec![Status::InSync]);
}

const OUTSIDE: &str = "[machine.Air]\nprofiles = [\"p\", \"l\"]\n\n[machine.Mini]\nprofiles = [\"k\", \"l\"]\n\n[profile.k]\n\n[profile.l]\n\n[profile.p]\n";

fn capture_files(sys: &FakeSystem, to: &str) -> i32 {
    let (ctx, mut state) = load_as(sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("files"),
        None,
        CaptureOptions::default().to(Some(to)).yes(true),
    )
    .unwrap()
}

#[test]
fn a_copy_stays_when_a_mac_outside_the_target_would_only_match_by_chance() {
    let sys = setup_as("Air", OUTSIDE);
    sys.add_file(Path::new("/repo/files/profiles/k/app.toml"), b"mine\n");
    sys.add_file(Path::new("/repo/files/profiles/l/app.toml"), b"l\n");
    sys.add_file(Path::new("/Users/test/app.toml"), b"mine\n");
    let (_, mut state) = load_as(&sys, "Air");
    state.set("files/app.toml", format!("sha256:{}", sha256(b"l\n")));
    state.save(&sys).unwrap();
    assert_eq!(capture_files(&sys, "profile:p"), 0);
    let text = |rel: &str| sys.file_text(&Path::new("/repo/files").join(rel));
    assert_eq!(text("profiles/p/app.toml").as_deref(), Some("mine\n"));
    assert_eq!(text("profiles/l/app.toml").as_deref(), Some("l\n"));
    assert_eq!(text("profiles/k/app.toml").as_deref(), Some("mine\n"));
}

#[test]
fn a_copy_that_only_differs_in_its_executable_bit_names_the_other_mac() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[profile.work]\n",
    );
    sys.add_file_mode(Path::new("/repo/files/home/bin/tool"), b"t\n", 0o644);
    sys.add_file_mode(
        Path::new("/repo/files/profiles/work/bin/tool"),
        b"t\n",
        0o755,
    );
    sys.add_file_mode(Path::new("/Users/test/bin/tool"), b"t\n", 0o644);
    let notes =
        crate::support::capture_notes(&sys, "Air", "files", Some("bin/tool"), Some(Layer::Shared));
    assert!(notes.contains("and on Mini"), "{notes}");
}

#[test]
fn only_layers_that_hold_a_copy_are_cleared() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = [\"p\"]\n\n[profile.p]\n");
    sys.add_file(Path::new("/repo/files/home/app.toml"), b"everyone\n");
    sys.add_file(Path::new("/repo/files/profiles/p/app.toml"), b"p\n");
    sys.add_file(Path::new("/Users/test/app.toml"), b"mine\n");
    let (ctx, mut state) = load_as(&sys, "Air");
    state.set("files/app.toml", format!("sha256:{}", sha256(b"p\n")));
    state.save(&sys).unwrap();
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&heimr::model::Entry> = rows.iter().map(|r| &r.entry).collect();
    let mut doc = ctx.load_doc().unwrap();
    let done = Files
        .capture(&ctx, &mut doc, &sel, Some(&Layer::Shared))
        .unwrap();
    assert_eq!(done.drop_files, vec!["files/profiles/p/app.toml"]);
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("the copy in profile:p has been removed")),
        "{:?}",
        done.notes
    );
}

#[test]
fn a_package_a_layer_above_the_target_still_lists_gets_no_exclusion_in_the_target() {
    let config = "[machine.Air]\nprofiles = [\"t\", \"q\"]\n\n[machine.Mini]\nprofiles = [\"q\"]\n\n[profile.t]\n\n[profile.q.packages]\nformulae = [\"jq\"]\n";
    let sys = setup_as("Air", config);
    let (ctx, _) = load_as(&sys, "Air");
    let e = Entry {
        id: heimr::model::EntryId::Package(PackageKind::Formula, "jq".into()),
        label: "formula jq".into(),
        display: None,
        repo: Some(Val::Present),
        mac: None,
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    };
    let mut doc = ctx.load_doc().unwrap();
    let done = Packages
        .capture(&ctx, &mut doc, &[&e], Some(&profile("t")))
        .unwrap();
    assert!(!doc.to_string().contains("-jq"), "{doc}");
    assert!(
        done.notes
            .iter()
            .any(|n| n.contains("profile:q still lists it and wins on this Mac")),
        "{:?}",
        done.notes
    );
}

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
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

const DOMAINS: [&str; 2] = ["dev.a", "dev.b"];

const KEYS: [&str; 3] = ["k1", "k2", "k3"];

const APPS: [&str; 2] = ["Stats", "Other"];

const APP_DOMAINS: [&str; 2] = ["eu.a", "eu.b"];

const PROFILES: [&str; 3] = ["work", "dev", "home"];

const MACHINES: [&str; 4] = ["Air", "Pro", "Mini", "Studio"];

const EXTRAS: [&str; 3] = ["Clock", "Siri", "Bluetooth"];

fn gen_items(rng: &mut Rng, out: &mut Vec<(Vec<String>, String)>) {
    let q = |s: &str| format!("{s:?}");
    for d in DOMAINS {
        for k in KEYS {
            if rng.chance(25) {
                out.push((
                    vec!["defaults".into(), q(d), k.into()],
                    format!("{}", rng.below(3)),
                ));
            }
            if rng.chance(8) {
                out.push((
                    vec!["defaults_host".into(), q(d), k.into()],
                    format!("{}", rng.below(3)),
                ));
            }
        }
        if rng.chance(30) {
            let mut v = Vec::new();
            for k in KEYS {
                if rng.chance(35) {
                    v.push(if rng.chance(35) {
                        format!("\"-{k}\"")
                    } else {
                        format!("\"{k}\"")
                    });
                }
            }
            if rng.chance(15) {
                v.push("\"zz\"".into());
            }
            out.push((
                vec!["defaults_reset".into(), q(d)],
                format!("[{}]", v.join(", ")),
            ));
        }
        if rng.chance(20) {
            let k = KEYS[rng.below(KEYS.len())];
            let mark = if rng.chance(35) { "-" } else { "" };
            out.push((
                vec!["defaults_host_reset".into(), q(d)],
                format!("[\"{mark}{k}\"]"),
            ));
        }
        if rng.chance(12) {
            let p = if rng.chance(50) {
                format!("files/defaults/{d}.plist")
            } else {
                format!("./files/defaults/{d}.plist")
            };
            out.push((vec!["defaults_whole".into(), q(d)], q(&p)));
        }
    }
    for a in APPS {
        if rng.chance(45) {
            let mut any = false;
            if rng.chance(45) {
                out.push((
                    vec!["apps".into(), a.into(), "domain".into()],
                    q(rng.pick::<&str>(&APP_DOMAINS)),
                ));
                any = true;
            }
            if rng.chance(15) {
                out.push((vec!["apps".into(), a.into(), "process".into()], q("P")));
                any = true;
            }
            for k in KEYS {
                if rng.chance(40) {
                    out.push((
                        vec!["apps".into(), a.into(), "values".into(), k.into()],
                        format!("{}", rng.below(3)),
                    ));
                    any = true;
                }
            }
            if !any {
                out.push((
                    vec!["apps".into(), a.into(), "launch".into()],
                    "true".into(),
                ));
            }
        }
    }
    for k in ["dark", "accent"] {
        if rng.chance(20) {
            out.push((
                vec!["appearance".into(), k.into()],
                format!("{}", rng.below(3)),
            ));
        }
    }
    if rng.chance(30) {
        let mut hide = Vec::new();
        let mut show = Vec::new();
        for e in EXTRAS {
            match rng.below(5) {
                0 => hide.push(format!("\"{e}\"")),
                1 => show.push(format!("\"{e}\"")),
                2 => hide.push(format!("\"-{e}\"")),
                3 => show.push(format!("\"-{e}\"")),
                _ => {}
            }
        }
        if !hide.is_empty() {
            out.push((
                vec!["menubar".into(), "hide_extras".into()],
                format!("[{}]", hide.join(", ")),
            ));
        }
        if !show.is_empty() {
            out.push((
                vec!["menubar".into(), "show_extras".into()],
                format!("[{}]", show.join(", ")),
            ));
        }
    }
    if rng.chance(20) {
        out.push((
            vec!["dock".into(), "left".into()],
            format!("[\"/Applications/{}.app\"]", rng.below(3)),
        ));
    }
    if rng.chance(15) {
        let p = *rng.pick(&[
            "files/wallpaper/a.jpg",
            "./files/wallpaper/a.jpg",
            "files/wallpaper/b.jpg",
        ]);
        out.push((vec!["wallpaper".into(), "source".into()], q("file")));
        out.push((vec!["wallpaper".into(), "path".into()], q(p)));
    }
    if rng.chance(15) {
        let p = *rng.pick(&[
            "files/defaults/t.plist",
            "./files/defaults/t.plist",
            "files/defaults/t.dev.plist",
        ]);
        out.push((vec!["terminal".into(), "plist".into()], q(p)));
    }
    if rng.chance(15) {
        out.push((
            vec!["files".into(), "mode".into(), q(".zshrc")],
            q(rng.pick::<&str>(&["600", "644"])),
        ));
    }
    if rng.chance(25) {
        let f = *rng.pick(&["[\"jq\"]", "[\"-jq\", \"gh\"]", "[\"gh\"]"]);
        out.push((vec!["packages".into(), "formulae".into()], f.into()));
    }
}

fn render_layer(
    rng: &mut Rng,
    prefix: &[String],
    items: &[(Vec<String>, String)],
    head: &mut String,
    body: &mut String,
) {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<Vec<String>, Vec<(Vec<String>, String)>> = BTreeMap::new();
    for (path, v) in items {
        let g = if path.len() > 2 {
            path[..path.len() - 1].to_vec()
        } else {
            path[..1].to_vec()
        };
        let rest = path[g.len()..].to_vec();
        groups.entry(g).or_default().push((rest, v.clone()));
    }
    for (g, kvs) in groups {
        match rng.below(3) {
            0 => {
                let mut full = prefix.to_vec();
                full.extend(g.iter().cloned());
                let _ = writeln!(body, "\n[{}]", full.join("."));
                for (rest, v) in kvs {
                    let _ = writeln!(body, "{} = {v}", rest.join("."));
                }
            }
            1 => {
                for (rest, v) in kvs {
                    let mut p = g.clone();
                    p.extend(rest);
                    let _ = writeln!(head, "{} = {v}", p.join("."));
                }
            }
            _ => {
                let inner: Vec<String> = kvs
                    .iter()
                    .map(|(rest, v)| format!("{} = {v}", rest.join(".")))
                    .collect();
                let _ = writeln!(head, "{} = {{ {} }}", g.join("."), inner.join(", "));
            }
        }
    }
}

fn gen_config(seed: u64) -> String {
    let mut rng = Rng::new(seed);
    let mut out = String::new();
    let mut items = Vec::new();
    gen_items(&mut rng, &mut items);
    for a in APPS {
        if rng.chance(97)
            && !items
                .iter()
                .any(|(p, _)| p.len() == 3 && p[0] == "apps" && p[1] == a && p[2] == "domain")
        {
            items.push((
                vec!["apps".into(), a.into(), "domain".into()],
                format!("{:?}", *rng.pick(&APP_DOMAINS)),
            ));
        }
    }
    let (mut head, mut body) = (String::new(), String::new());
    render_layer(&mut rng, &[], &items, &mut head, &mut body);
    out.push_str(&head);
    out.push_str(&body);
    let n = 3 + rng.below(2);
    for p in PROFILES {
        let mut items = Vec::new();
        gen_items(&mut rng, &mut items);
        let (mut head, mut body) = (String::new(), String::new());
        let prefix = vec!["profile".to_string(), p.to_string()];
        render_layer(&mut rng, &prefix, &items, &mut head, &mut body);
        let _ = writeln!(out, "\n[profile.{p}]\n{head}{body}");
    }
    for m in &MACHINES[..n] {
        let mut ps: Vec<String> = Vec::new();
        for p in PROFILES {
            if rng.chance(50) {
                ps.push(format!("\"{p}\""));
            }
        }
        if !ps.is_empty() && rng.chance(20) {
            let dup = ps[rng.below(ps.len())].clone();
            ps.insert(rng.below(ps.len() + 1), dup);
        }
        if rng.chance(1) {
            ps.push("\"ghost\"".into());
        }
        let mut items = Vec::new();
        gen_items(&mut rng, &mut items);
        let (mut head, mut body) = (String::new(), String::new());
        let prefix = vec!["machine".to_string(), m.to_string()];
        render_layer(&mut rng, &prefix, &items, &mut head, &mut body);
        let _ = writeln!(
            out,
            "\n[machine.{m}]\nprofiles = [{}]\n{head}{body}",
            ps.join(", ")
        );
    }
    out
}

fn pool() -> Vec<(&'static str, String)> {
    let mut v = Vec::new();
    for d in DOMAINS {
        for k in KEYS {
            v.push(("defaults", format!("{d}/{k}")));
            v.push(("defaults", format!("host:{d}/{k}")));
        }
        v.push(("defaults", format!("{d}/zz")));
        v.push(("defaults", format!("whole:{d}")));
    }
    for a in APPS {
        for k in KEYS {
            v.push(("apps", format!("{a}/{k}")));
        }
    }
    v.push(("appearance", "dark".into()));
    v.push(("appearance", "accent".into()));
    for e in EXTRAS {
        v.push(("menubar", format!("extra/{e}")));
    }
    v.push(("dock", "left".into()));
    v.push(("wallpaper", "desktop".into()));
    v.push(("terminal", "profile/Basic".into()));
    v.push(("files", ".zshrc".into()));
    v.push(("packages", "formula/jq".into()));
    v.push(("packages", "formula/gh".into()));
    v.push(("sudo", "touch_id".into()));
    v
}

fn kind(area: &str) -> AreaKind {
    AreaKind::parse(area).unwrap()
}

fn eid(area: &str, id: &str) -> EntryId {
    EntryId::parse(kind(area), id).unwrap()
}

type Remover = Box<dyn Fn(&mut dyn TableLike) -> bool>;

fn remover(area: &str, id: &str) -> Remover {
    let id = id.to_string();
    match area {
        "defaults" => {
            if id.starts_with("whole:") {
                let d = id.strip_prefix("whole:").unwrap().to_string();
                return Box::new(move |t| tomlutil::remove_key(t, &["defaults_whole"], &d));
            }
            let (host, rest) = match id.strip_prefix("host:") {
                Some(r) => (true, r.to_string()),
                None => (false, id.clone()),
            };
            let (domain, key) = rest
                .split_once('/')
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .unwrap();
            let sec = if host { "defaults_host" } else { "defaults" };
            Box::new(move |t| {
                let unreset = format!("-{key}");
                let resets = format!("{sec}_reset");
                let value = tomlutil::remove_key(t, &[sec, &domain], &key);
                let reset = tomlutil::remove_from_array(t, &[&resets], &domain, &key);
                let cancel = tomlutil::remove_from_array(t, &[&resets], &domain, &unreset);
                value || reset || cancel
            })
        }
        "apps" => {
            let (name, key) = id
                .split_once('/')
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .unwrap();
            Box::new(move |t| tomlutil::remove_key(t, &["apps", &name, "values"], &key))
        }
        "appearance" => Box::new(move |t| tomlutil::remove_key(t, &["appearance"], &id)),
        "menubar" => {
            let name = id.strip_prefix("extra/").unwrap().to_string();
            Box::new(move |t| {
                let unmark = format!("-{name}");
                let mut hit = false;
                for list in ["show_extras", "hide_extras"] {
                    hit |= tomlutil::remove_from_array(t, &["menubar"], list, &name);
                    hit |= tomlutil::remove_from_array(t, &["menubar"], list, &unmark);
                }
                hit
            })
        }
        "dock" => Box::new(move |t| tomlutil::remove_key(t, &["dock"], &id)),
        "wallpaper" => Box::new(move |t| t.remove("wallpaper").is_some()),
        "files" => Box::new(move |t| tomlutil::remove_key(t, &["files", "mode"], &id)),
        "sudo" => Box::new(move |t| t.remove("sudo").is_some()),
        _ => Box::new(|_| false),
    }
}

fn full_values(
    text: &str,
    machines: &[String],
    area: &str,
    id: &str,
) -> Option<Vec<Option<String>>> {
    let c = Config::parse(text).ok()?;
    Some(
        machines
            .iter()
            .map(|m| match c.desired_for(m) {
                Ok(d) => areas::entry_value(&d, &eid(area, id)),
                Err(e) => Some(format!("\u{0}error {e}")),
            })
            .collect(),
    )
}

fn all_layers(machines: &[String]) -> Vec<Layer> {
    let mut v = vec![Layer::Shared];
    for p in PROFILES {
        v.push(Layer::Profile(p.into()));
    }
    for m in machines {
        v.push(Layer::Machine(m.clone()));
    }
    v
}

#[test]
fn slices_resolve_like_the_whole_file() {
    let cases: u64 = std::env::var("SLICE_CASES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(if cfg!(debug_assertions) { 300 } else { 3000 });
    let base: u64 = std::env::var("SLICE_BASE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let mut checked = 0;
    let mut skipped = 0;
    let mut failures = Vec::new();
    for seed in base..base + cases {
        let text = gen_config(seed);
        let Ok(doc) = text.parse::<DocumentMut>() else {
            skipped += 1;
            continue;
        };
        if Config::parse(&text).is_err() {
            skipped += 1;
            continue;
        }
        let c = Config::parse(&text).unwrap();
        let machines: Vec<String> = c.machine_names();
        let broken = machines.iter().any(|m| c.desired_for(m).is_err());
        if broken && std::env::var("SLICE_BROKEN").is_err() {
            skipped += 1;
            continue;
        }
        let mut rng = Rng::new(seed ^ 0xabcdef);
        for (area, id) in pool() {
            let sliced = areas::resolved_values(&c, &doc, &machines, &eid(area, &id));
            let full = full_values(&doc.to_string(), &machines, area, &id);
            checked += 1;
            if sliced != full {
                failures.push(format!(
                    "seed {seed} {area} {id}: slice {sliced:?} full {full:?}\n{text}"
                ));
                continue;
            }
            if broken {
                continue;
            }
            let rm = remover(area, &id);
            for _ in 0..3 {
                let layers: Vec<Layer> = all_layers(&machines)
                    .into_iter()
                    .filter(|_| rng.chance(40))
                    .collect();
                let mut whole = doc.clone();
                let mut slice = areas::entry_slice(&doc, &eid(area, &id));
                let mut hits_w = Vec::new();
                let mut hits_s = Vec::new();
                for l in &layers {
                    hits_w.push(
                        tomlutil::layer_table_mut(&mut whole, l, false)
                            .map(&rm)
                            .unwrap_or(false),
                    );
                    hits_s.push(
                        tomlutil::layer_table_mut(&mut slice, l, false)
                            .map(&rm)
                            .unwrap_or(false),
                    );
                }
                let mut w2 = whole.clone();
                tomlutil::keep_layer_headers(&mut w2);
                let a = areas::resolved_values(&c, &slice, &machines, &eid(area, &id));
                let b = full_values(&w2.to_string(), &machines, area, &id);
                if a != b || hits_w != hits_s {
                    failures.push(format!(
                        "seed {seed} {area} {id} stripped {:?}: slice {a:?} (hits {hits_s:?}) whole {b:?} (hits {hits_w:?})\n{text}",
                        layers.iter().map(|l| l.label()).collect::<Vec<_>>()
                    ));
                }
            }
        }
        if failures.len() > 5 {
            break;
        }
    }
    eprintln!("checked {checked}, skipped configs {skipped}");
    assert!(
        failures.is_empty(),
        "{} mismatches, first:\n{}",
        failures.len(),
        failures
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n=====\n")
    );
}

#[test]
fn hand_written_layer_shapes_resolve_like_the_whole_file() {
    let configs = [
        "[sudo]\ntouch_id = true\n\n[profile.work.sudo]\ntouch_id = false\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\n\n[machine.Mini.sudo]\n",
        "profile.work.defaults.\"dev.a\".k1 = 2\nprofile.dev.defaults_reset.\"dev.a\" = [\"k1\", \"-k2\"]\nmachine.Air.profiles = [\"work\", \"dev\"]\nmachine.Pro = { profiles = [\"dev\", \"work\"], defaults = { \"dev.a\" = { k2 = 5 } } }\nmachine.Mini.profiles = [\"dev\", \"dev\"]\n\n[defaults.\"dev.a\"]\nk1 = 1\nk2 = 1\n",
        "profile = { work = { apps = { Stats = { values = { k1 = 3 } } } }, dev = { apps = { Stats = { domain = \"eu.b\" } } } }\n\n[apps.Stats]\ndomain = \"eu.a\"\nvalues = { k1 = 1, k2 = 1 }\n\n[machine.Air]\nprofiles = [\"work\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\"]\napps.Stats.values.k1 = 9\n\n[machine.Mini]\nprofiles = [\"work\"]\n",
        "defaults_whole = { \"dev.a\" = \"./files/defaults/dev.a.plist\" }\n\n[defaults.\"dev.a\"]\nk1 = 1\n\n[profile.work]\ndefaults_whole.\"dev.a\" = \"files/defaults/dev.a.plist\"\n\n[profile.work.defaults_reset]\n\"dev.a\" = [\"k1\"]\n\n[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Pro]\n\n[machine.Mini]\nprofiles = [\"work\", \"ghost\"]\n",
    ];
    for text in configs {
        let doc: DocumentMut = text.parse().expect("toml");
        let c = Config::parse(text).expect("config");
        let machines = c.machine_names();
        for (area, id) in pool() {
            let sliced = areas::resolved_values(&c, &doc, &machines, &eid(area, &id));
            let full = full_values(text, &machines, area, &id);
            assert_eq!(sliced, full, "{area} {id}\n{text}");
        }
    }
}

fn resolved(sys: &FakeSystem, m: &str, domain: &str, key: &str) -> Option<toml::Value> {
    let c = heimr::config::Config::parse(&text(sys)).unwrap();
    let d = c.desired_for(m).unwrap();
    d.defaults
        .get(&(domain.to_string(), false))
        .and_then(|k| k.get(key))
        .cloned()
}

#[test]
fn a_profile_listed_twice_counts_where_it_wins() {
    let config = "[machine.Air]\nprofiles = [\"x\", \"dev\"]\n\n[machine.Pro]\nprofiles = [\"dev\", \"work\", \"dev\"]\n\n[profile.x]\n\n[profile.work.defaults.\"dev.t\"]\nk = 5\n\n[profile.dev.defaults.\"dev.t\"]\nk = 2\n";
    let sys = setup_as("Air", config);
    assert_eq!(
        resolved(&sys, "Pro", "dev.t", "k"),
        Some(toml::Value::Integer(2))
    );
    sys.set_plist("defaults export dev.t -", &dict(&[("k", int(9))]));
    let (ctx, mut state) = load_as(&sys, "Air");
    commands::capture_to(
        &ctx,
        &mut state,
        Some("defaults"),
        Some("dev.t/k"),
        CaptureOptions::default()
            .all(true)
            .to(Some("profile:x"))
            .yes(true),
    )
    .unwrap();
    let pro = resolved(&sys, "Pro", "dev.t", "k");
    assert_eq!(
        pro,
        Some(toml::Value::Integer(2)),
        "Pro does not use profile:x; it had 2, now {pro:?}\n{}",
        text(&sys)
    );
}

#[test]
fn config_layers_merge() {
    let cfg = heimr::config::Config::parse(
        "[packages]\nformulae = [\"gh\"]\ncasks = [\"stats\"]\n\n[profile.dev.packages]\ncasks = [\"zed\", \"vscode\"]\n\n[machine.A]\nprofiles = [\"dev\"]\n\n[machine.A.packages]\ncasks = [\"-zed\", \"steam\"]\n\n[defaults.\"com.apple.dock\"]\ntilesize = 33.0\n\n[machine.A.defaults.\"com.apple.dock\"]\ntilesize = 40.0\n",
    )
    .unwrap();
    let d = cfg.desired_for("A").unwrap();
    let casks: Vec<&str> = d.casks.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(casks, vec!["stats", "vscode", "steam"]);
    assert_eq!(d.formulae, vec!["gh"]);
    assert_eq!(
        d.defaults[&("com.apple.dock".to_string(), false)]["tilesize"],
        toml::Value::Float(40.0)
    );
    assert_eq!(
        cfg.desired_for("B").unwrap().formulae,
        vec!["gh"],
        "an unlisted machine receives the shared layer"
    );
    assert_eq!(
        cfg.layers_with_package(PackageKind::Cask, "zed"),
        vec!["profile:dev"]
    );
    assert_eq!(
        cfg.layers_with_package(PackageKind::Cask, "steam"),
        vec!["machine:A"]
    );
}

#[test]
fn a_domain_header_without_quotes_is_refused_instead_of_written_as_com() {
    let refused = |text: &str| {
        Config::parse(text)
            .unwrap()
            .desired_for("Pro")
            .err()
            .map(|e| e.to_string())
    };
    let message = refused("[defaults.com.apple.dock]\nautohide = true\n").expect("refused");
    assert!(
        message.contains("[defaults.\"com.apple.dock\"]"),
        "{message}"
    );
    let message =
        refused("[defaults_host.com.apple.screensaver]\nidleTime = 0\n").expect("refused");
    assert!(
        message.contains("[defaults_host.\"com.apple.screensaver\"]"),
        "{message}"
    );
    for header in [
        "im.riot.app",
        "md.obsidian",
        "pl.maketheweb.cleanshotx",
        "cc.ffitch.shottr",
        "cx.c3.theunarchiver",
        "pro.writer.mac",
        "it.bloop.airbuddy",
        "company.thebrowser.Browser",
        "notion.id",
    ] {
        let message = refused(&format!("[defaults.{header}]\nk = 1\n")).expect(header);
        assert!(message.contains(&format!("\"{header}\"")), "{message}");
    }
    assert_eq!(
        refused("[defaults.\"com.apple.dock\"]\nautohide = true\n"),
        None
    );
    assert_eq!(
        refused("[defaults.pbs.NSServicesStatus]\nx = 1\n"),
        None,
        "a domain without dots may hold a dictionary"
    );
    let c = Config::parse("[defaults.com.apple.dock]\nautohide = true\n").unwrap();
    assert_eq!(
        heimr::config::split_domains(&c.all_layers()[0].1.clone()).len(),
        1
    );
}

#[test]
fn an_inline_dictionary_in_a_domain_without_dots_is_a_value() {
    let refused = |text: &str| Config::parse(text).unwrap().desired_for("Pro").is_err();
    for section in ["defaults", "defaults_host"] {
        assert!(!refused(&format!(
            "[{section}.kitty]\nfont = {{ family = \"Iosevka\" }}\n"
        )));
        assert!(refused(&format!(
            "[{section}.kitty.font]\nfamily = \"Iosevka\"\n"
        )));
        assert!(refused(&format!(
            "[{section}]\nkitty.font = {{ family = \"Iosevka\" }}\n"
        )));
        assert!(refused(&format!(
            "[{section}.kitty]\nfont.family = \"Iosevka\"\n"
        )));
    }
}

#[test]
fn a_dotted_key_in_a_domain_without_dots_is_called_a_key() {
    let refused = |text: &str| {
        Config::parse(text)
            .unwrap()
            .desired_for("Pro")
            .unwrap_err()
            .to_string()
    };
    for (domain, key) in [("\"pbs\"", "ui.compact"), ("kitty", "font.family")] {
        let message = refused(&format!("[defaults.{domain}]\n{key} = true\n"));
        assert!(
            message.contains(&format!("\"{key}\" = <value>"))
                && !message.contains("reads as the domain"),
            "{message}"
        );
    }
    let message = refused("[defaults.com]\napple.dock.autohide = true\n");
    assert!(message.contains("reads as the domain \"com\""), "{message}");
}

#[test]
fn a_key_with_dots_without_quotes_is_refused() {
    let refused = |text: &str| {
        Config::parse(text)
            .unwrap()
            .desired_for("Pro")
            .err()
            .map(|e| e.to_string())
    };
    let message = refused("[defaults.NSGlobalDomain]\ncom.apple.swipescrolldirection = false\n")
        .expect("refused");
    assert!(
        message.contains("\"com.apple.swipescrolldirection\" = <value>"),
        "{message}"
    );
    assert!(refused(
        "[apps.Mouse]\ndomain = \"com.example.mouse\"\n\n[apps.Mouse.values]\ncom.apple.mouse.tapBehavior = 1\n"
    )
    .is_some());
    assert_eq!(
        refused("[defaults.NSGlobalDomain]\n\"com.apple.swipescrolldirection\" = false\n"),
        None
    );
}

#[test]
fn a_dotted_key_is_refused_whatever_its_first_part_and_a_dictionary_is_allowed() {
    let refused = |text: &str| {
        Config::parse(text)
            .unwrap()
            .desired_for("Pro")
            .err()
            .map(|e| e.to_string())
    };
    let message = refused(
        "[defaults.\"com.apple.Safari\"]\nWebKitPreferences.developerExtrasEnabled = true\n",
    )
    .expect("refused");
    assert!(
        message.contains("\"WebKitPreferences.developerExtrasEnabled\" = <value>"),
        "{message}"
    );
    assert!(refused(
        "[defaults.\"com.apple.Safari\"]\nExtensionsPreferences.ShareMenu.displayOrder = 1\n"
    )
    .is_some());
    for allowed in [
        "[defaults.\"com.example.app\"]\nui = { compact = true }\n",
        "[defaults.\"com.example.app\".name]\nfirst = \"a\"\n",
        "[defaults.\"com.apple.Safari\"]\n\"WebKitPreferences.developerExtrasEnabled\" = true\n",
    ] {
        assert_eq!(refused(allowed), None, "{allowed}");
    }
}

#[test]
fn a_long_list_of_profiles_is_ordered_in_linear_time() {
    let many: Vec<String> = (0..60_000).map(|i| format!("p{i}")).collect();
    let start = std::time::Instant::now();
    let chain = layers::chain(&many, "Air");
    assert!(start.elapsed().as_secs() < 3, "{:?}", start.elapsed());
    assert_eq!(chain.len(), 60_002);
    assert_eq!(chain[1], Layer::Profile("p0".into()));
}
