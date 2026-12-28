use crate::support::{child, dock_export, load, load_as, printed, setup_as, text};
use heimr::edit::{dock_move, DockSpot};
use heimr::fake::FakeSystem;
use heimr::model::Status;
use heimr::ui::{NotFound, WrongUse};

const LEFT: &str = "[dock]\nleft = [\n  # daily\n  \"/Applications/Safari.app\",\n  \"/Applications/Mail.app\", # work\n  \"spacer\",\n  \"/Applications/Notes.app\",\n  \"spacer\",\n]\nright = [\"~/Downloads\", \"~/Documents\"]\n\n[machine.Air]\n\n[machine.Mini]\n";

fn go(sys: &FakeSystem, needle: &str, spot: DockSpot, to: Option<&str>) -> anyhow::Result<i32> {
    let (ctx, mut state) = load(sys);
    dock_move(&ctx, &mut state, needle, spot, to)
}

fn sides(sys: &FakeSystem, machine: &str) -> (Vec<String>, Vec<String>) {
    let dock = load(sys)
        .0
        .config
        .desired_for(machine)
        .unwrap()
        .dock
        .unwrap();
    let short = |list: Option<Vec<String>>| -> Vec<String> {
        let list = list.unwrap_or_default();
        list.iter()
            .map(|e| {
                e.rsplit('/')
                    .next()
                    .unwrap()
                    .trim_end_matches(".app")
                    .to_string()
            })
            .collect()
    };
    (short(dock.left), short(dock.right))
}

fn left(sys: &FakeSystem) -> String {
    sides(sys, "Air").0.join(" ")
}

#[test]
fn an_entry_moves_and_its_comments_go_along() {
    let sys = setup_as("Air", LEFT);
    go(&sys, "mail", DockSpot::First, None).unwrap();
    assert_eq!(
        text(&sys),
        LEFT.replace(
            "  # daily\n  \"/Applications/Safari.app\",\n  \"/Applications/Mail.app\", # work\n",
            "  \"/Applications/Mail.app\", # work\n  # daily\n  \"/Applications/Safari.app\",\n"
        )
    );
}

#[test]
fn every_spot_counts_without_the_entry_that_moves() {
    for (needle, spot, want) in [
        (
            "Safari",
            DockSpot::After("Notes"),
            "Mail spacer Notes Safari spacer",
        ),
        (
            "Safari",
            DockSpot::Before("Notes"),
            "Mail spacer Safari Notes spacer",
        ),
        (
            "Notes",
            DockSpot::Before("/Applications/Mail.app"),
            "Safari Notes Mail spacer spacer",
        ),
        (
            "Notes",
            DockSpot::After("Safari"),
            "Safari Notes Mail spacer spacer",
        ),
        ("Safari", DockSpot::Last, "Mail spacer Notes spacer Safari"),
        ("spacer", DockSpot::First, "spacer Safari Mail spacer Notes"),
        (
            "spacer",
            DockSpot::After("spacer"),
            "Safari Mail spacer spacer Notes",
        ),
        (
            "Mail",
            DockSpot::After("Safari"),
            "Safari Mail spacer Notes spacer",
        ),
        ("spacer", DockSpot::Last, "Safari Mail spacer Notes spacer"),
    ] {
        let sys = setup_as("Air", LEFT);
        assert_eq!(go(&sys, needle, spot, None).unwrap(), 0);
        assert_eq!(left(&sys), want, "{needle} {spot:?}");
        assert_eq!(sides(&sys, "Air").1, ["Downloads", "Documents"]);
    }
    let sys = setup_as("Air", LEFT);
    go(&sys, "~/Documents", DockSpot::First, None).unwrap();
    assert_eq!(sides(&sys, "Air").1, ["Documents", "Downloads"]);
}

#[test]
fn a_move_for_one_mac_leaves_the_others_alone_and_can_be_taken_back() {
    let sys = setup_as("Air", LEFT);
    go(&sys, "Notes", DockSpot::First, Some("here")).unwrap();
    assert!(left(&sys).starts_with("Notes Safari"));
    assert!(sides(&sys, "Mini").0.join(" ").starts_with("Safari Mail"));
    go(&sys, "Notes", DockSpot::After("spacer"), None).unwrap();
    assert_eq!(text(&sys), LEFT);
}

#[test]
fn what_cannot_move_is_refused_and_changes_nothing() {
    for (needle, spot, needed) in [
        ("Nova", DockSpot::First, "is not in this Mac's Dock list"),
        ("Mail", DockSpot::After("Nova"), "is not on the left side"),
        ("Mail", DockSpot::After("Downloads"), "only within its side"),
        ("Mail", DockSpot::Before("Mail"), "is the entry to move"),
        (
            "Mail",
            DockSpot::Before("/Applications/Mail.app"),
            "is the entry to move",
        ),
    ] {
        let sys = setup_as("Air", LEFT);
        let why = go(&sys, needle, spot, None).unwrap_err();
        assert!(why.to_string().contains(needed), "{needle} {spot:?}: {why}");
        let kind = why.downcast_ref::<NotFound>().is_some();
        assert_eq!(kind, !needed.contains("entry to move"), "{why}");
        assert_eq!(why.downcast_ref::<WrongUse>().is_some(), !kind, "{why}");
        assert_eq!(text(&sys), LEFT);
    }
}

#[test]
fn a_moved_entry_waits_for_apply() {
    let config = "[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n";
    let sys = setup_as("Air", config);
    let apps = ["/Applications/Safari.app", "/Applications/Mail.app"];
    dock_export(&sys, &apps);
    let status = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        let options = Default::default();
        heimr::commands::status(&ctx, &mut state, Some("dock"), None, options).unwrap();
        let rows = heimr::commands::collect(&ctx, &state, Some("dock"), None).unwrap();
        rows[0].status
    };
    assert_eq!(status(&sys), Status::InSync);
    go(&sys, "Mail", DockSpot::First, None).unwrap();
    assert_eq!(status(&sys), Status::Apply);
}

#[test]
fn move_child() {
    if !child() {
        return;
    }
    let sys = setup_as("Air", LEFT);
    go(&sys, "Mail", DockSpot::Last, Some("shared")).unwrap();
    go(&sys, "Mail", DockSpot::Last, None).unwrap();
    let (ctx, mut state) = load_as(&sys, "Air");
    dock_move(
        &ctx,
        &mut state,
        "Mail",
        DockSpot::First,
        Some("machine:Mini"),
    )
    .unwrap();
}

#[test]
fn a_move_says_from_where_to_where() {
    let out = printed!("move_child");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for needle in [
        "Moved /Applications/Mail.app from position 2 to position 5 of the left side in shared.",
        "/Applications/Mail.app is already at position 5 of the left side.",
        "this Mac does not use machine:Mini; the Macs that use it rebuild their Docks",
        "heimr apply dock",
    ] {
        assert!(flat.contains(needle), "{needle}\n{out}");
    }
}

#[test]
fn a_dock_that_is_not_in_the_repo_yet_is_captured_first() {
    let bare = "[machine.Air]\n\n[machine.Mini]\n";
    let left = "[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[machine.Air]\n";
    let right = "[dock]\nright = [\"~/Downloads\"]\n\n[machine.Air]\n";
    let way = "; `heimr capture dock` takes over the Dock as it is";
    for (config, name, why) in [
        (
            bare,
            "Mail",
            format!("heimr.toml has no Dock list on Air yet{way}"),
        ),
        (
            right,
            "Mail",
            format!("heimr.toml has no list for the left side of the Dock on Air yet{way}"),
        ),
        (left, "Mail", "is not in this Mac's Dock list".to_string()),
        (right, "Nova", "is not in this Mac's Dock list".to_string()),
    ] {
        let sys = setup_as("Air", config);
        dock_export(
            &sys,
            &["/Applications/Safari.app", "/Applications/Mail.app"],
        );
        let moved = go(&sys, name, DockSpot::First, None).unwrap_err();
        let (ctx, mut state) = load(&sys);
        let removed = heimr::edit::dock_remove(&ctx, &mut state, name, None).unwrap_err();
        for error in [moved, removed] {
            assert!(error.to_string().contains(&why), "{config}: {error}");
            assert!(error.is::<NotFound>());
        }
        assert_eq!(text(&sys), config);
    }
    let sys = setup_as("Air", bare);
    dock_export(
        &sys,
        &["/Applications/Safari.app", "/Applications/Mail.app"],
    );
    let (ctx, mut state) = load(&sys);
    heimr::commands::capture(&ctx, &mut state, Some("dock"), None, true).unwrap();
    go(&sys, "Mail", DockSpot::First, None).unwrap();
    assert_eq!(left_of_dock(&sys), ["Mail", "Safari"]);
}

fn left_of_dock(sys: &FakeSystem) -> Vec<String> {
    sides(sys, "Air").0
}
