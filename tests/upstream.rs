use heimr::ctx::Ctx;
use heimr::doctor::{interfaces, Level};
use heimr::runner::{self, Item, Tool};
use heimr::system::RealSystem;
use std::path::PathBuf;

fn armed() -> bool {
    std::env::var("HEIMR_UPSTREAM").as_deref() == Ok("1")
}

fn repo() -> PathBuf {
    let dir = std::env::temp_dir().join("heimr-upstream");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("heimr.toml"),
        "[packages]\nformulae = [\"tree\"]\ncasks = [\"hiddenbar\"]\n",
    )
    .unwrap();
    dir
}

#[test]
#[ignore = "runs the real Homebrew; the weekly upstream job sets HEIMR_UPSTREAM=1"]
fn homebrew_mas_and_cargo_still_answer_as_heimr_expects() {
    if !armed() {
        return;
    }
    let sys = RealSystem;
    let dir = repo();
    let ctx = Ctx::load(
        &sys,
        Some(dir.clone()),
        Some("upstream".into()),
        Some(dir.join("state.json")),
    )
    .unwrap();
    let found = interfaces(&ctx);
    for x in &found {
        println!("{:?} {} {:?}", x.level, x.text, x.detail);
    }
    let problems: Vec<String> = found
        .iter()
        .filter(|x| x.level == Level::Problem)
        .map(|x| x.full())
        .collect();
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
#[ignore = "reinstalls tree with the real Homebrew; the weekly upstream job sets HEIMR_UPSTREAM=1"]
fn the_progress_parser_still_reads_a_real_homebrew_run() {
    if !armed() {
        return;
    }
    let sys = RealSystem;
    let dir = repo();
    let ctx = Ctx::load(
        &sys,
        Some(dir.clone()),
        Some("upstream".into()),
        Some(dir.join("state.json")),
    )
    .unwrap();
    let items = vec![Item::new("tree", "tree", "")];
    let outcome = runner::run(
        &ctx,
        &runner::Job {
            tag: "upstream",
            title: "Test",
            tool: Tool::Brew,
            cmd: "brew",
            args: &["reinstall", "--formula", "tree"],
            env: &runner::BREW_ENV,
            items: &items,
            keep_root: false,
        },
    )
    .unwrap();
    assert_eq!(outcome.code, 0);
    assert!(
        outcome.reported[0],
        "Homebrew's output no longer tells heimr when a package is done; see {:?}",
        outcome.log
    );
}
