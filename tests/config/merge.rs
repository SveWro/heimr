use crate::Rng;
use heimr::merge::{merge3, merge3_with, Prefer};
use std::collections::BTreeMap;
use toml_edit::DocumentMut;

fn merged(base: &str, ours: &str, theirs: &str) -> String {
    let m = merge3(base, ours, theirs).expect("merge");
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let _: DocumentMut = m.text.parse().unwrap_or_else(|e| panic!("{}\n{e}", m.text));
    m.text
}

#[test]
fn changes_in_different_sections_are_both_kept() {
    let base = "[machine.Air]\n\n[machine.Pro]\n";
    let ours = "[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"rust\"]\n\n[machine.Pro]\n";
    let theirs = "[machine.Air]\n\n[machine.Pro]\n\n[machine.Pro.packages]\ncasks = [\"fuse-t\"]\n";
    let text = merged(base, ours, theirs);
    assert!(
        text.contains("[machine.Air.packages]\nformulae = [\"rust\"]"),
        "{text}"
    );
    assert!(
        text.contains("[machine.Pro.packages]\ncasks = [\"fuse-t\"]"),
        "{text}"
    );
    let pro = text.find("[machine.Pro]").unwrap();
    let pro_packages = text.find("[machine.Pro.packages]").unwrap();
    assert!(pro < pro_packages, "{text}");
}

#[test]
fn two_additions_at_the_same_place_are_both_kept_with_their_comments() {
    let base = "formulae = [\n  \"git\", # vcs\n  \"jq\",\n  \"ripgrep\",\n]\n";
    let ours = "formulae = [\n  \"git\", # vcs\n  \"jq\",\n  \"ripgrep\",\n  \"zsh\", # shell\n]\n";
    let theirs =
        "formulae = [\n  \"git\", # vcs\n  \"jq\",\n  \"ripgrep\",\n  \"zoxide\", # jumps\n]\n";
    let text = merged(base, ours, theirs);
    assert_eq!(
        text,
        "formulae = [\n  \"git\", # vcs\n  \"jq\",\n  \"ripgrep\",\n  \"zoxide\", # jumps\n  \"zsh\", # shell\n]\n"
    );
}

#[test]
fn a_removal_and_an_addition_combine() {
    let base = "formulae = [\"git\", \"jq\"]\n";
    let ours = "formulae = [\"git\", \"jq\", \"ripgrep\"]\n";
    let theirs = "formulae = [\"git\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "formulae = [\"git\", \"ripgrep\"]\n"
    );
}

#[test]
fn the_same_value_changed_differently_is_a_conflict() {
    let base = "[defaults.\"dev.test\"]\nk = 1\nother = 1\n";
    let ours = "[defaults.\"dev.test\"]\nk = 2\nother = 1\n";
    let theirs = "[defaults.\"dev.test\"]\nk = 3\nother = 5\n";
    let m = merge3(base, ours, theirs).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
    assert_eq!(m.conflicts[0].path, "defaults.dev.test.k");
    assert_eq!(m.conflicts[0].ours, "2");
    assert_eq!(m.conflicts[0].theirs, "3");
}

#[test]
fn a_long_login_in_a_conflict_is_hidden_before_it_is_cut() {
    let side = |token: &str| {
        let token = token.repeat(60);
        format!("[tap]\nurl = \"https://me:{token}@git.example/x.git\"\n")
    };
    let m = merge3(&side("a"), &side("b"), &side("c")).unwrap();
    let hidden = "\"https://***@git.example/x.git\"";
    assert_eq!(m.conflicts[0].ours, hidden);
    assert_eq!(
        m.conflicts[0].theirs,
        format!("{hidden}; the login in https://***@git.example/x.git differs")
    );
}

#[test]
fn a_list_entry_with_another_login_on_each_side_says_so() {
    let side = |token: &str| {
        format!("[packages]\ntaps = [{{ name = \"me/tap\", url = \"https://{token}@git.example/x.git\" }}]\n")
    };
    for base in [side("a"), String::new()] {
        let m = merge3(&base, &side("b"), &side("c")).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        let theirs = &m.conflicts[0].theirs;
        assert!(
            theirs.ends_with("; the login in https://***@git.example/x.git differs"),
            "{theirs}"
        );
        assert!(!m.conflicts[0].ours.contains("login"), "{:?}", m.conflicts);
    }
}

#[test]
fn a_change_on_one_side_wins_over_no_change() {
    let base = "[defaults.\"dev.test\"]\nk = 1\nj = 1\n";
    let ours = "[defaults.\"dev.test\"]\nk = 1\nj = 2\n";
    let theirs = "[defaults.\"dev.test\"]\n# bigger\nk = 4\nj = 1\n";
    let text = merged(base, ours, theirs);
    assert!(text.contains("k = 4") && text.contains("j = 2"), "{text}");
    let theirs = "[defaults.\"dev.test\"]\nk = 1\nj = 1\n# new key\nn = 7 # seven\n";
    let text = merged(base, ours, theirs);
    assert!(text.contains("# new key\nn = 7 # seven"), "{text}");
}

#[test]
fn a_reordered_dock_next_to_an_addition_is_a_conflict() {
    let base = "[dock]\nleft = [\"/A.app\", \"/B.app\"]\n";
    let ours = "[dock]\nleft = [\"/A.app\", \"/B.app\", \"/C.app\"]\n";
    let theirs = "[dock]\nleft = [\"/B.app\", \"/A.app\"]\n";
    let m = merge3(base, ours, theirs).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
    assert_eq!(m.conflicts[0].path, "dock.left");
    let text = merged(base, base, theirs);
    assert!(text.contains("[\"/B.app\", \"/A.app\"]"), "{text}");
}

#[test]
fn a_changed_entry_keeps_its_place() {
    let base = "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/Applications\" },\n  \"zed\",\n]\n";
    let ours = "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/Applications\" },\n  \"vlc\",\n  \"zed\",\n]\n";
    let theirs = "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/Applications/Messenger\" },\n  \"zed\",\n]\n";
    let text = merged(base, ours, theirs);
    assert_eq!(
        text,
        "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/Applications/Messenger\" },\n  \"vlc\",\n  \"zed\",\n]\n"
    );
}

#[test]
fn a_removed_table_that_the_other_side_changed_is_a_conflict() {
    let base = "[machine.Old]\n\n[machine.Old.dock]\nleft = [\"/A.app\"]\n";
    let ours = "[machine.Old]\n\n[machine.Old.dock]\nleft = [\"/A.app\", \"/B.app\"]\n";
    let theirs = "";
    let m = merge3(base, ours, theirs).unwrap();
    assert!(!m.conflicts.is_empty());
}

#[test]
fn the_same_addition_on_both_sides_is_not_duplicated() {
    let base = "formulae = [\"git\"]\n";
    let ours = "formulae = [\"git\", \"jq\"]\n";
    let theirs = "formulae = [\"git\", \"jq\", \"wget\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "formulae = [\"git\", \"jq\", \"wget\"]\n"
    );
}

#[test]
fn identical_sides_short_cut() {
    let base = "a = 1\n";
    let side = "a = 2 # two\n";
    assert_eq!(merged(base, side, side), side);
    assert_eq!(merged(base, base, side), side);
    assert_eq!(merged(base, side, base), side);
}

fn conflicts(base: &str, ours: &str, theirs: &str) -> Vec<String> {
    merge3(base, ours, theirs)
        .expect("merge")
        .conflicts
        .into_iter()
        .map(|c| c.path)
        .collect()
}

#[test]
fn the_same_entry_changed_two_ways_is_a_conflict() {
    let base = "casks = [\"aldente\", { name = \"element\", appdir = \"/A\" }, \"zed\"]\n";
    let ours = "casks = [\"aldente\", { name = \"element\", appdir = \"/Y\" }, \"zed\"]\n";
    let theirs = "casks = [\"aldente\", { name = \"element\", appdir = \"/Z\" }, \"zed\"]\n";
    assert_eq!(conflicts(base, ours, theirs), vec!["casks[element]"]);
    let base = "appstore = [{ name = \"Keynote\", id = 1 }]\n";
    let ours = "appstore = [{ name = \"Keynote\", id = 2 }]\n";
    let theirs = "appstore = [{ name = \"Keynote\", id = 3 }]\n";
    assert_eq!(conflicts(base, ours, theirs), vec!["appstore[Keynote]"]);
    let base = "taps = [{ name = \"a/b\", trusted = true }]\n";
    let ours = "taps = [{ name = \"a/b\", trusted = false }]\n";
    let theirs = "taps = [{ name = \"a/b\", url = \"x\", trusted = true }]\n";
    assert_eq!(conflicts(base, ours, theirs), vec!["taps[a/b]"]);
}

#[test]
fn a_removed_entry_the_other_side_changed_is_a_conflict() {
    let base = "casks = [\"aldente\", \"element\", \"zed\"]\n";
    let ours = "casks = [\"aldente\", \"zed\"]\n";
    let theirs = "casks = [\"aldente\", { name = \"element\", appdir = \"/Y\" }, \"zed\"]\n";
    assert_eq!(conflicts(base, ours, theirs), vec!["casks[element]"]);
    assert_eq!(conflicts(base, theirs, ours), vec!["casks[element]"]);
}

#[test]
fn an_addition_next_to_a_changed_entry_keeps_its_side() {
    let base = "casks = [\"aldente\", { name = \"element\", appdir = \"/A\" }, \"zed\"]\n";
    let ours =
        "casks = [\"aldente\", \"discord\", { name = \"element\", appdir = \"/A\" }, \"zed\"]\n";
    let theirs = "casks = [\"aldente\", { name = \"element\", appdir = \"/Chat\" }, \"zed\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "casks = [\n  \"aldente\",\n  \"discord\",\n  { name = \"element\", appdir = \"/Chat\" },\n  \"zed\",\n]\n"
    );
    let base = "taps = [{ name = \"acme/tools\", trusted = true }, \"zeta/x\"]\n";
    let ours = "taps = [{ name = \"acme/tools\", trusted = false }, \"zeta/x\"]\n";
    let theirs =
        "taps = [\"aardvark/first\", { name = \"acme/tools\", trusted = true }, \"zeta/x\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "taps = [\"aardvark/first\", { name = \"acme/tools\", trusted = false }, \"zeta/x\"]\n"
    );
}

#[test]
fn comments_from_both_sides_are_kept() {
    let base = "[defaults.\"com.apple.dock\"]\ntilesize = 40\nautohide = false\n\n[packages]\nformulae = [\n  \"git\",\n  \"jq\",\n]\n";
    let ours = "[defaults.\"com.apple.dock\"]\ntilesize = 40\nautohide = false\n\n[packages]\nformulae = [\n  \"git\",\n  \"jq\",\n  \"zsh\",\n]\n";
    let theirs = "[defaults.\"com.apple.dock\"]\n# small icons\ntilesize = 40\nautohide = true # I like it hidden\n\n# tools\n[packages]\nformulae = [\n  \"fzf\",\n  \"git\", # version control\n  \"jq\",\n]\n";
    let text = merged(base, ours, theirs);
    assert!(text.contains("# small icons\ntilesize = 40"), "{text}");
    assert!(
        text.contains("autohide = true # I like it hidden"),
        "{text}"
    );
    assert!(text.contains("# tools\n[packages]"), "{text}");
    assert!(text.contains("\"git\", # version control"), "{text}");
    assert!(
        text.contains("\"fzf\"") && text.contains("\"zsh\""),
        "{text}"
    );
    let base = "alpha = 1 # one\n";
    let ours = "alpha = 1 # one\nbeta = 1\n";
    let theirs = "alpha = 2 # two\n";
    assert_eq!(merged(base, ours, theirs), "alpha = 2 # two\nbeta = 1\n");
    let base = "x = [\n  \"a\",\n  \"b\",\n]\n";
    let ours = "x = [\n  \"a\",\n  \"b\",\n  \"c\",\n]\n";
    let theirs = "x = [\n  \"a\",\n  \"b\",\n  # more later\n]\n";
    let text = merged(base, ours, theirs);
    assert!(text.contains("# more later"), "{text}");
}

#[test]
fn duplicate_spacers_align_by_position() {
    let base = "left = [\"/S.app\", \"spacer:small\", \"/Mail.app\", \"/Notes.app\", \"spacer:small\", \"/Music.app\"]\n";
    let ours =
        "left = [\"/S.app\", \"spacer:small\", \"/Notes.app\", \"spacer:small\", \"/Music.app\"]\n";
    let theirs = "left = [\"/S.app\", \"spacer:small\", \"/Mail.app\", \"/Calendar.app\", \"/Notes.app\", \"spacer:small\", \"/Music.app\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "left = [\n  \"/S.app\",\n  \"spacer:small\",\n  \"/Calendar.app\",\n  \"/Notes.app\",\n  \"spacer:small\",\n  \"/Music.app\",\n]\n"
    );
    let ours =
        "left = [\"/S.app\", \"/Mail.app\", \"/Notes.app\", \"spacer:small\", \"/Music.app\"]\n";
    let theirs = "left = [\"/S.app\", \"spacer:small\", \"/Mail.app\", \"spacer:small\", \"/Notes.app\", \"spacer:small\", \"/Music.app\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "left = [\n  \"/S.app\",\n  \"/Mail.app\",\n  \"spacer:small\",\n  \"/Notes.app\",\n  \"spacer:small\",\n  \"/Music.app\",\n]\n"
    );
}

#[test]
fn a_reorder_on_either_side_next_to_another_change_is_a_conflict() {
    let base = "left = [\"/A\", \"/B\", \"/C\"]\n";
    let moved = "left = [\"/C\", \"/A\", \"/B\"]\n";
    let added = "left = [\"/A\", \"/B\", \"/C\", \"/D\"]\n";
    assert_eq!(conflicts(base, moved, added), vec!["left"]);
    assert_eq!(conflicts(base, added, moved), vec!["left"]);
}

#[test]
fn sorted_lists_stay_sorted_and_appends_keep_push_order() {
    let base = "formulae = [\"git\", \"jq\"]\n";
    let ours = "formulae = [\"git\", \"htop\", \"jq\"]\n";
    let theirs = "formulae = [\"git\", \"hyperfine\", \"jq\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "formulae = [\n  \"git\",\n  \"htop\",\n  \"hyperfine\",\n  \"jq\",\n]\n"
    );
    let base = "left = [\"/Z.app\", \"/A.app\"]\n";
    let ours = "left = [\"/Z.app\", \"/A.app\", \"/First.app\"]\n";
    let theirs = "left = [\"/Z.app\", \"/A.app\", \"/Second.app\"]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "left = [\n  \"/Z.app\",\n  \"/A.app\",\n  \"/First.app\",\n  \"/Second.app\",\n]\n"
    );
}

#[test]
fn a_table_emptied_on_one_side_takes_the_other_sides_additions() {
    let base = "[defaults.\"com.apple.finder\"]\nShowPathbar = true\n\n[machine.Air]\n";
    let ours = "[defaults.\"com.apple.finder\"]\nShowPathbar = true\nShowStatusBar = true\n\n[machine.Air]\n";
    let theirs =
        "[machine.Air]\n\n[machine.Air.defaults.\"com.apple.finder\"]\nShowPathbar = true\n";
    let text = merged(base, ours, theirs);
    assert!(
        text.contains("[defaults.\"com.apple.finder\"]\nShowStatusBar = true"),
        "{text}"
    );
    assert!(
        !text.contains("[defaults.\"com.apple.finder\"]\nShowPathbar"),
        "{text}"
    );
    assert!(
        text.contains("[machine.Air.defaults.\"com.apple.finder\"]\nShowPathbar = true"),
        "{text}"
    );
    let base = "casks = [\"a\"]\n";
    assert!(conflicts(base, "casks = []\n", "").is_empty());
}

#[test]
fn prefer_settles_every_conflict() {
    let base = "k = 1\ncasks = [{ name = \"e\", appdir = \"/A\" }]\n";
    let ours = "k = 2\ncasks = [{ name = \"e\", appdir = \"/Y\" }]\n";
    let theirs = "k = 3\ncasks = [{ name = \"e\", appdir = \"/Z\" }]\n";
    let o = merge3_with(base, ours, theirs, Prefer::Ours).unwrap();
    assert!(o.conflicts.is_empty());
    assert!(
        o.text.contains("k = 2") && o.text.contains("/Y"),
        "{}",
        o.text
    );
    let t = merge3_with(base, ours, theirs, Prefer::Theirs).unwrap();
    assert!(t.conflicts.is_empty());
    assert!(
        t.text.contains("k = 3") && t.text.contains("/Z"),
        "{}",
        t.text
    );
}

#[test]
fn the_files_own_indentation_is_kept() {
    let base = "x = [\n    \"a\",\n    \"b\",\n]\n";
    let ours = "x = [\n    \"a\",\n    \"b\",\n    \"c\",\n]\n";
    let theirs = "x = [\n    \"a0\",\n    \"a\",\n    \"b\",\n]\n";
    assert_eq!(
        merged(base, ours, theirs),
        "x = [\n    \"a0\",\n    \"a\",\n    \"b\",\n    \"c\",\n]\n"
    );
}

fn clean(b: &str, o: &str, t: &str) -> String {
    let m = merge3(b, o, t).expect("merge");
    assert!(
        m.conflicts.is_empty(),
        "conflicts {:?}\n{}",
        m.conflicts,
        m.text
    );
    m.text
}

#[test]
fn an_empty_table_added_on_one_side_is_kept() {
    let base = "[machine.Air]\n\n[defaults.\"a.b\"]\nk = 1\nj = 1\n";
    let ours = "[machine.Air]\n\n[defaults.\"a.b\"]\nk = 2\nj = 1\n";
    let theirs = "[machine.Air]\n\n[machine.New]\n\n[defaults.\"a.b\"]\nk = 1\nj = 1\n";
    assert!(
        clean(base, ours, theirs).contains("[machine.New]"),
        "{}",
        clean(base, ours, theirs)
    );
    assert!(
        clean(base, theirs, ours).contains("[machine.New]"),
        "{}",
        clean(base, theirs, ours)
    );
}

#[test]
fn the_same_profile_deleted_on_both_sides_is_not_a_conflict() {
    let base =
        "[profile.work]\nx = 1\n\n[profile.home]\ny = 1\n\n[defaults.\"a.b\"]\nk = 1\nj = 1\n";
    let ours = "[profile.home]\ny = 1\n\n[defaults.\"a.b\"]\nk = 2\nj = 1\n";
    let theirs = "[profile.home]\ny = 1\n\n[defaults.\"a.b\"]\nk = 1\nj = 2\n";
    let text = clean(base, ours, theirs);
    assert!(!text.contains("profile.work"), "{text}");
}

#[test]
fn a_comment_after_the_last_entry_without_trailing_comma_survives() {
    let base = "formulae = [\n  \"git\",\n  \"jq\"\n  # \"wget\", later\n]\nother = 1\n";
    let ours =
        "formulae = [\n  \"curl\",\n  \"git\",\n  \"jq\"\n  # \"wget\", later\n]\nother = 1\n";
    let theirs = "formulae = [\n  \"git\",\n  \"jq\"\n  # \"wget\", later\n]\nother = 2\n";
    let text = clean(base, ours, theirs);
    assert!(
        text.contains("# \"wget\", later"),
        "kept by both sides, lost:\n{text}"
    );
    let base = "formulae = [\n  \"git\",\n  \"jq\"\n]\nother = 1\n";
    let ours = "formulae = [\n  \"git\",\n  \"jq\"\n]\nother = 2\n";
    let theirs = "formulae = [\n  \"git\",\n  \"jq\"\n  # \"wget\", later\n]\nother = 1\n";
    let text = clean(base, ours, theirs);
    assert!(
        text.contains("# \"wget\", later"),
        "added by one side, lost:\n{text}"
    );
}

#[test]
fn a_comment_on_an_entry_the_other_side_changed_survives() {
    let base =
        "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/A\" },\n  \"zed\",\n]\n";
    let ours =
        "casks = [\n  \"aldente\",\n  { name = \"element\", appdir = \"/B\" },\n  \"zed\",\n]\n";
    let theirs = "casks = [\n  \"aldente\",\n  # the chat app\n  { name = \"element\", appdir = \"/A\" },\n  \"zed\",\n]\n";
    for (o, t) in [(ours, theirs), (theirs, ours)] {
        let text = clean(base, o, t);
        assert!(
            text.contains("# the chat app") && text.contains("/B"),
            "{text}"
        );
    }
}

#[test]
fn a_comment_on_an_entry_the_other_side_moved_survives() {
    let base = "left = [\n  \"/A\",\n  \"/B\",\n  \"/C\",\n]\n";
    let ours = "left = [\n  \"/C\",\n  \"/A\",\n  \"/B\",\n]\n";
    let theirs = "left = [\n  \"/A\",\n  \"/B\",\n  \"/C\", # keep\n]\n";
    for (o, t) in [(ours, theirs), (theirs, ours)] {
        let text = clean(base, o, t);
        assert!(text.contains("# keep"), "{text}");
    }
}

#[test]
fn spacers_added_at_different_places_are_both_kept() {
    let base = "[dock]\nleft = [\"/A.app\", \"/B.app\"]\n";
    let ours = "[dock]\nleft = [\"spacer:small\", \"/A.app\", \"/B.app\"]\n";
    let theirs = "[dock]\nleft = [\"/A.app\", \"/B.app\", \"spacer:small\"]\n";
    for (o, t) in [(ours, theirs), (theirs, ours)] {
        let text = clean(base, o, t);
        assert_eq!(text.matches("spacer:small").count(), 2, "{text}");
    }
}

#[test]
fn a_removed_key_combines_like_an_empty_list() {
    let base = "[packages]\ncasks = [\"a\"]\nformulae = [\"git\"]\n";
    let ours = "[packages]\ncasks = [\"a\", \"b\"]\nformulae = [\"git\"]\n";
    let emptied = "[packages]\ncasks = []\nformulae = [\"git\"]\n";
    let removed = "[packages]\nformulae = [\"git\"]\n";
    let a = clean(base, ours, emptied);
    assert!(a.contains("casks = [\"b\"]"), "{a}");
    let b = clean(base, ours, removed);
    assert!(b.contains("casks = [\"b\"]"), "{b}");
}

#[test]
fn end_of_file_comments_from_both_sides_are_kept() {
    let base = "a = 1\nb = 1\n";
    let ours = "a = 2\nb = 1\n# end A\n";
    let theirs = "a = 1\nb = 2\n# end B\n";
    let text = clean(base, ours, theirs);
    assert!(
        text.contains("# end A") && text.contains("# end B"),
        "{text}"
    );
}

#[test]
fn a_comment_removed_on_one_side_stays_removed() {
    let base = "x = [\n  \"a\",\n  # old\n]\n";
    let ours = "x = [\n  \"a\",\n]\n";
    let theirs = "x = [\n  \"a\",\n  # old\n  # new\n]\n";
    let text = clean(base, ours, theirs);
    assert!(!text.contains("# old") && text.contains("# new"), "{text}");
}

#[test]
fn the_same_addition_keeps_the_comment_one_side_gave_it() {
    let base = "f = [\n  \"a\",\n]\n";
    let ours = "f = [\n  \"a\",\n  \"b\",\n]\n";
    let theirs = "f = [\n  \"a\",\n  \"b\", # why b\n]\n";
    let text = clean(base, ours, theirs);
    assert!(text.contains("# why b"), "{text}");
}

#[test]
fn a_preference_array_changed_on_both_sides_is_a_conflict() {
    let base = "[defaults.NSGlobalDomain]\nAppleLanguages = [\"en-US\", \"de-DE\"]\n";
    let ours = "[defaults.NSGlobalDomain]\nAppleLanguages = [\"en-US\", \"fr-FR\"]\n";
    let theirs = "[defaults.NSGlobalDomain]\nAppleLanguages = [\"en-US\", \"es-ES\"]\n";
    let m = merge3(base, ours, theirs).unwrap();
    assert!(!m.conflicts.is_empty(), "silently merged into:\n{}", m.text);
}

#[test]
fn a_comment_above_a_header_survives_a_blank_line_change_on_the_other_side() {
    let base = "a = 1\n\n[dock]\nleft = [\"/A\"]\n";
    let ours = "[dock]\nleft = [\"/A\"]\n";
    let theirs = "a = 1\n\n# my dock\n[dock]\nleft = [\"/A\"]\n";
    let text = clean(base, ours, theirs);
    assert!(text.contains("# my dock"), "{text}");
}

#[test]
fn a_new_inline_table_keeps_its_form_and_comment() {
    let base = "[machine.Air]\n\n[defaults.\"a.b\"]\nk = 1\n";
    let ours = "[machine.Air]\n\n[defaults.\"a.b\"]\nk = 2\n";
    let theirs = "[machine.Air]\nwallpaper = { source = \"file\", path = \"files/wallpaper/sea.jpg\" } # the sea\n\n[defaults.\"a.b\"]\nk = 1\n";
    let text = clean(base, ours, theirs);
    assert!(
        text.contains(
            "wallpaper = { source = \"file\", path = \"files/wallpaper/sea.jpg\" } # the sea"
        ),
        "{text}"
    );
}

fn outcome(b: &str, o: &str, t: &str) -> (String, Vec<String>) {
    let m = merge3(b, o, t).expect("merge");
    (m.text, m.conflicts.into_iter().map(|c| c.path).collect())
}

#[test]
fn a_comment_added_above_an_existing_one_stays_above_it() {
    let b = "k = 1\nformulae = [\n  # explains git\n  \"git\",\n  \"jq\",\n]\n";
    let o = "k = 2\nformulae = [\n  # explains git\n  \"git\",\n  \"jq\",\n]\n";
    let t = "k = 1\nformulae = [\n  # --- Tools ---\n  # explains git\n  \"git\",\n  \"jq\",\n]\n";
    let n = outcome(b, o, t);
    let n2 = outcome(b, t, o);
    for m in [&n.0, &n2.0] {
        assert!(
            m.contains("# --- Tools ---\n  # explains git") && m.contains("k = 2"),
            "{m}"
        );
    }
}

#[test]
fn a_banner_added_on_one_side_keeps_both_rules() {
    let b = "k = 1\ncasks = [\n  \"firefox\",\n  \"zed\",\n]\n";
    let o = "k = 2\ncasks = [\n  \"firefox\",\n  \"zed\",\n]\n";
    let t =
        "k = 1\ncasks = [\n  # ------\n  # Browsers\n  # ------\n  \"firefox\",\n  \"zed\",\n]\n";
    let n = outcome(b, o, t);
    assert!(
        n.0.contains("# ------\n  # Browsers\n  # ------"),
        "the banner is mangled:\n{}",
        n.0
    );
}

#[test]
fn comments_at_the_end_of_a_list_keep_their_order() {
    let b = "k = 1\ncasks = [\n  \"firefox\",\n  \"zed\",\n  # later: arc\n]\n";
    let o = "k = 2\ncasks = [\n  \"firefox\",\n  \"zed\",\n  # later: arc\n]\n";
    let t = "k = 1\ncasks = [\n  \"firefox\",\n  \"zed\",\n  # candidates:\n  # later: arc\n]\n";
    let n = outcome(b, o, t);
    assert!(
        n.0.contains("# candidates:\n  # later: arc"),
        "the comments at the end of the list changed order:\n{}",
        n.0
    );
}

#[test]
fn a_comment_after_a_table_header_survives_a_change_on_the_other_side() {
    let b = "k = 1\n\n[dock]\nleft = [\"/A\"]\n";
    let o = "k = 2\n\n[dock]\nleft = [\"/A\"]\n";
    let t = "k = 1\n\n# the dock\n[dock] # left side only\nleft = [\"/A\"]\n";
    let n = outcome(b, o, t);
    assert!(
        n.0.contains("# left side only"),
        "the comment after the [dock] header is lost:\n{}",
        n.0
    );
}

fn loaded(base: &str, ours: &str, theirs: &str, prefer: Prefer) -> String {
    let m = merge3_with(base, ours, theirs, prefer).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    heimr::config::Config::parse(&m.text).unwrap_or_else(|e| panic!("{e:#}\n{}", m.text));
    m.text
}

const EVERY: [Prefer; 3] = [Prefer::Neither, Prefer::Ours, Prefer::Theirs];

#[test]
fn a_commented_inline_table_removed_here_takes_the_key_added_there() {
    let gone = "[files]\ndir = \"files\"\n";
    let base = format!("{gone}# private\nmode = {{ \".ssh/config\" = \"600\" }}\n");
    let more = base.replace("\"600\" }", "\"600\", \".netrc\" = \"600\" }");
    let want = format!("{gone}# private\nmode = {{ \".netrc\" = \"600\" }}\n");
    for prefer in EVERY {
        assert_eq!(loaded(&base, gone, &more, prefer), want);
        assert_eq!(loaded(&base, &more, gone, prefer), want);
    }
}

#[test]
fn a_commented_inline_table_removed_here_can_be_taken_as_changed_there() {
    let base = "[defaults]\n# Dock\n\"com.apple.dock\" = { autohide = true }\n";
    let changed = base.replace("true", "false");
    let asked = merge3(base, "", &changed).unwrap();
    assert_eq!(asked.conflicts.len(), 1, "{:?}", asked.conflicts);
    assert_eq!(loaded(base, "", &changed, Prefer::Theirs), changed);
    assert_eq!(loaded(base, "", &changed, Prefer::Ours), "");
}

#[test]
fn an_inline_table_becomes_a_section_when_the_other_side_has_comments_in_it() {
    let base = "[machine.Air]\n\n[defaults]\n# Dock\n\"com.x\" = { k = 1, z = 2 }\n";
    let changed = base.replace("z = 2", "z = 3");
    let section =
        "[machine.Air]\n\n[defaults]\n\n# Dock\n[defaults.\"com.x\"]\nk = 1 # why\nz = 2\n";
    for prefer in EVERY {
        let want = section.replace("z = 2", "z = 3");
        assert_eq!(loaded(base, &changed, section, prefer), want);
        assert_eq!(loaded(base, section, &changed, prefer), want);
    }
    let ours = "[defaults]\n\"com.x\" = { k = 1 } # mine\n";
    let theirs = "[defaults.\"com.x\"]\n# bigger\nz = 2 # icons\n";
    assert_eq!(
        loaded("", ours, theirs, Prefer::Neither),
        "[defaults]\n\n[defaults.\"com.x\"] # mine\nk = 1\n# bigger\nz = 2 # icons\n"
    );
}

#[test]
fn an_inline_table_stays_one_when_the_section_brings_no_comment_inside() {
    let base = "[defaults]\n\"com.x\" = { k = 1, z = 2 }\n";
    let ours = base.replace("z = 2", "z = 3");
    let theirs = "# Dock\n[defaults.\"com.x\"]\nk = 1\nz = 2\na = 4\n";
    assert_eq!(
        loaded(base, &ours, theirs, Prefer::Neither),
        "[defaults]\n# Dock\n\"com.x\" = { k = 1, z = 3, a = 4 }\n"
    );
}

#[test]
fn a_commented_value_that_became_a_section_still_loads() {
    let base = "[defaults.\"com.x\"]\n# why\nk = 1\nz = 2\n";
    let ours = base.replace("z = 2", "z = 3");
    let theirs = "[defaults.\"com.x\"]\nz = 2\n\n[defaults.\"com.x\".k]\na = 1\n";
    assert_eq!(
        loaded(base, &ours, theirs, Prefer::Neither),
        "[defaults.\"com.x\"]\nz = 3\n\n[defaults.\"com.x\".k]\na = 1\n"
    );
    let ours = base.replace("# why\nk = 1", "# why not\nk = 5");
    loaded(base, &ours, theirs, Prefer::Theirs);
}

#[test]
fn a_comment_on_a_value_stays_out_of_the_header_that_replaced_it() {
    let base = "[defaults.\"com.x\"]\nk = 1\nz = 2\n";
    let section = "[defaults.\"com.x\"]\nz = 2\n\n[defaults.\"com.x\".k]\na = 1\n";
    let list = "[packages]\ncasks = [\"a\"]\n";
    let tables = "[packages]\n\n[[packages.casks]]\nname = \"a\"\nappdir = \"/Apps\"\n";
    for (plain, key, want) in [(base, "k = 1", section), (list, "casks = ", tables)] {
        let above = |text: &str| plain.replace(key, &format!("{text}{key}"));
        for (old, new) in [("", "# why\n"), ("# why\n", "# why not\n"), ("# why\n", "")] {
            for prefer in EVERY {
                assert_eq!(loaded(&above(old), want, &above(new), prefer), want);
                assert_eq!(loaded(&above(old), &above(new), want, prefer), want);
            }
        }
        let changed = above("# why\n")
            .replace("k = 1", "k = 5")
            .replace("\"a\"", "\"b\"");
        let old = above("# old\n");
        assert_eq!(merge3(&old, &changed, want).unwrap().conflicts.len(), 1);
        assert_eq!(loaded(&old, &changed, want, Prefer::Theirs), want);
        assert_eq!(loaded(&old, want, &changed, Prefer::Ours), want);
        for text in [
            loaded(&old, &changed, want, Prefer::Ours),
            loaded(&old, want, &changed, Prefer::Theirs),
        ] {
            assert!(
                ["# why\nk = 5\n", "# why\ncasks = [\"b\"]\n"]
                    .iter()
                    .any(|line| text.contains(line))
                    && !text.contains("name ="),
                "{text}"
            );
        }
    }
}

#[test]
fn a_section_goes_below_the_dotted_keys_it_belongs_to() {
    let base = "[machine.Mini]\nprofiles = []\n";
    let ours = "[machine.Mini]\nprofiles = []\n\n[machine]\nAir.ssh = \"air.local\"\n";
    let theirs = format!("{base}\n[machine.Air.packages]\ncasks = [\"x\"]\n");
    assert_eq!(
        loaded(base, ours, &theirs, Prefer::Neither),
        format!("{ours}\n[machine.Air.packages]\ncasks = [\"x\"]\n")
    );
    loaded(base, &theirs, ours, Prefer::Neither);
}

#[test]
fn comments_behind_a_header_or_an_opening_bracket_are_joined() {
    for (line, below) in [
        ("[files]", "early = [\"a\"]\n"),
        ("[packages]\nformulae = [", "  \"git\",\n]\n"),
    ] {
        let with = |remark: &str| format!("{line}{remark}\n{below}");
        for (base, ours, theirs, want) in [
            (" # old", " # for all", " # two", " # for all # two"),
            ("", " # for all", " # two", " # for all # two"),
            (
                " # old",
                " # old, more",
                " # old, more, too",
                " # old, more, too",
            ),
            (" # old", "", " # two", " # two"),
            (" # old", " # two", "", " # two"),
            (" # old", "", " # old", ""),
        ] {
            let text = loaded(&with(base), &with(ours), &with(theirs), Prefer::Neither);
            assert_eq!(text, with(want), "{base} {ours} {theirs}");
        }
    }
}

#[test]
fn the_comment_of_a_removed_entry_goes_with_it() {
    let list = |top: &str, entries: &str| {
        format!("[machine.Air]\n\n[packages]\ncargo = [{top}\n{entries}]\n")
    };
    let bat = "  \"bat\", # needed on the old Mac\n";
    for top in ["", " # from crates.io"] {
        let base = list(top, bat);
        let more = list(top, &format!("{bat}  \"hexyl\",\n"));
        let want = list(top, "  \"hexyl\",\n");
        let gone = "[machine.Air]\n";
        assert_eq!(loaded(&base, gone, &more, Prefer::Neither), want);
        assert_eq!(loaded(&base, &more, gone, Prefer::Neither), want);
    }
}

#[test]
fn a_profile_named_defaults_merges_additions_without_a_conflict() {
    let b = "[profile.defaults.packages]\nformulae = [\"git\"]\n";
    let o = "[profile.defaults.packages]\nformulae = [\"git\", \"jq\"]\n";
    let t = "[profile.defaults.packages]\nformulae = [\"git\", \"wget\"]\n";
    let n = outcome(b, o, t);
    assert!(n.1.is_empty(), "unexpected conflicts: {:?}", n.1);
}

#[test]
fn the_same_move_on_both_sides_plus_a_closing_comment_is_not_a_conflict() {
    let b = "[dock]\nleft = [\n  \"/Applications/Safari.app\",\n  \"/Applications/Mail.app\",\n  \"/Applications/Notes.app\"\n]\n";
    let o = "[dock]\nleft = [\n  \"/Applications/Mail.app\",\n  \"/Applications/Safari.app\",\n  \"/Applications/Notes.app\"\n]\n";
    let t = "[dock]\nleft = [\n  \"/Applications/Mail.app\",\n  \"/Applications/Safari.app\",\n  \"/Applications/Notes.app\"\n  # Notes remains last\n]\n";
    let n = outcome(b, o, t);
    let n2 = outcome(b, t, o);
    assert!(
        n.1.is_empty() && n2.1.is_empty(),
        "unexpected conflicts {:?} {:?}",
        n.1,
        n2.1
    );
}

#[test]
fn the_same_move_with_a_trailing_comma_keeps_the_comments() {
    let b = "[dock]\nleft = [\n  \"/S\",\n  \"/M\",\n  \"/N\",\n]\n";
    let o = "[dock]\nleft = [\n  \"/M\",\n  \"/S\",\n  \"/N\",\n]\n";
    let t = "[dock]\nleft = [\n  \"/M\",\n  \"/S\",\n  \"/N\",\n  # Notes remains last\n]\n";
    for n in [outcome(b, o, t), outcome(b, t, o)] {
        assert!(n.1.is_empty(), "{:?}", n.1);
        assert!(n.0.contains("# Notes remains last"), "{}", n.0);
    }
    let t2 = "[dock]\nleft = [\n  \"/M\",\n  \"/S\", # mail first\n  \"/N\",\n]\n";
    for n in [outcome(b, o, t2), outcome(b, t2, o)] {
        assert!(n.1.is_empty(), "{:?}", n.1);
        assert!(n.0.contains("\"/S\", # mail first"), "{}", n.0);
    }
}

#[test]
fn both_comments_above_a_value_survive_when_one_side_also_changes_it() {
    let b = "[defaults.\"com.apple.dock\"]\nautohide = false\ntilesize = 48\n";
    let o =
        "[defaults.\"com.apple.dock\"]\n# hide on the laptop\nautohide = false\ntilesize = 48\n";
    let t = "[defaults.\"com.apple.dock\"]\n# since macOS 15\nautohide = true\ntilesize = 48\n";
    for n in [outcome(b, o, t), outcome(b, t, o)] {
        assert!(
            n.0.contains("# hide on the laptop") && n.0.contains("# since macOS 15"),
            "{}",
            n.0
        );
        assert!(n.0.contains("autohide = true"), "{}", n.0);
    }
}

#[test]
fn a_crlf_file_merges_with_both_comments_and_consistent_line_endings() {
    let b = "a = 1\r\nb = 1\r\nc = 1\r\n";
    let o = "# ours\r\na = 1\r\nb = 2\r\nc = 1\r\n";
    let t = "# theirs\r\na = 1\r\nb = 1\r\nc = 2\r\n";
    let n = outcome(b, o, t);
    assert!(n.1.is_empty(), "{:?}", n.1);
    assert!(
        n.0.contains("# ours") && n.0.contains("# theirs"),
        "{:?}",
        n.0
    );
    assert!(n.0.contains("b = 2") && n.0.contains("c = 2"), "{:?}", n.0);
    let crlf = n.0.matches("\r\n").count();
    assert!(crlf == 0 || crlf == n.0.matches('\n').count(), "{:?}", n.0);
}

#[test]
fn indentation_and_blank_lines_survive_comments_added_on_both_sides() {
    let b = "[machine.Air]\n  # group: display\n\n  # about scale\n  scale = 1\n  other = 1\n";
    let o = "[machine.Air]\n  # group: display\n\n  # about scale\n  # ours\n  scale = 1\n  other = 2\n";
    let t = "[machine.Air]\n  # group: display\n\n  # about scale\n  # theirs\n  scale = 1\n  other = 1\n";
    for n in [outcome(b, o, t), outcome(b, t, o)] {
        assert!(
            n.0.contains("  scale = 1") && n.0.contains("other = 2"),
            "{}",
            n.0
        );
        assert!(
            n.0.contains("  # group: display\n\n  # about scale\n"),
            "{}",
            n.0
        );
        assert!(
            n.0.contains("  # ours\n") && n.0.contains("  # theirs\n"),
            "{}",
            n.0
        );
    }
}

#[test]
fn a_package_named_like_a_spacer_added_on_both_sides_appears_once() {
    let b = "[packages]\ncasks = [\"arc\", \"zed\"]\nx = 1\n";
    let o = "[packages]\ncasks = [\"spacer-tool\", \"arc\", \"zed\"]\nx = 2\n";
    let t = "[packages]\ncasks = [\"arc\", \"zed\", \"spacer-tool\"]\nx = 1\n";
    let n = outcome(b, o, t);
    assert_eq!(n.0.matches("spacer-tool").count(), 1, "{}", n.0);
}

fn clean_both_ways(b: &str, o: &str, t: &str) -> [String; 2] {
    [clean(b, o, t), clean(b, t, o)]
}

#[test]
fn a_comment_on_a_dock_spacer_survives_when_the_list_is_otherwise_equal() {
    let b = "[dock]\nleft = [\n  \"/Applications/Safari.app\",\n  \"spacer\",\n  \"/Applications/Mail.app\",\n]\n\n[defaults.\"dev.x\"]\na = 1\n";
    let o = b.replace("a = 1", "a = 2");
    let t = b.replace(
        "  \"spacer\",\n",
        "  # ---- mail and chat ----\n  \"spacer\", # keep\n",
    );
    for m in clean_both_ways(b, &o, &t) {
        assert!(
            m.contains("# ---- mail and chat ----") && m.contains("# keep") && m.contains("a = 2"),
            "{m}"
        );
    }
}

#[test]
fn comments_on_two_spacers_stay_with_their_own_spacer() {
    let b = "[dock]\nleft = [\n  \"/A\",\n  \"spacer\",\n  \"/B\",\n  \"spacer\",\n  \"/C\",\n]\nx = 1\n";
    let o = b.replace("x = 1", "x = 2");
    let t = "[dock]\nleft = [\n  \"/A\",\n  \"spacer\",\n  \"/B\",\n  # before C\n  \"spacer\",\n  \"/C\",\n]\nx = 1\n";
    for m in clean_both_ways(b, &o, t) {
        assert!(m.contains("\"/B\",\n  # before C\n  \"spacer\","), "{m}");
    }
}

#[test]
fn trailing_comments_stay_on_their_own_lines_without_a_final_newline() {
    let b = "a = 1\nb = 1\n# x";
    let o = "a = 2\nb = 1\n# x\n# ours";
    let t = "a = 1\nb = 2\n# x\n# theirs";
    for m in clean_both_ways(b, o, t) {
        assert!(
            !m.contains("# theirs# ours") && !m.contains("# ours# theirs"),
            "{m:?}"
        );
        assert!(m.contains("# ours") && m.contains("# theirs"), "{m:?}");
        assert!(m.contains("a = 2") && m.contains("b = 2"), "{m:?}");
    }
}

#[test]
fn a_comment_deleted_on_one_side_stays_deleted_when_the_other_only_added_the_final_newline() {
    let b = "a = 1\nb = 1\n# note: remove zsh later";
    let o = "a = 2\nb = 1\n# note: remove zsh later\n";
    let t = "a = 1\nb = 1\n";
    for m in clean_both_ways(b, o, t) {
        assert!(!m.contains("# note"), "{m:?}");
    }
}

#[test]
fn the_same_comment_added_on_both_sides_appears_once() {
    let b = "a = 1\nb = 1\n";
    let o = "a = 2\nb = 1\n# todo: zsh\n";
    let t = "a = 1\nb = 2\n# todo: zsh";
    for m in clean_both_ways(b, o, t) {
        assert_eq!(m.matches("todo: zsh").count(), 1, "{m:?}");
    }
}

#[test]
fn re_indenting_a_comment_does_not_count_as_a_change_to_its_words() {
    let b = "[packages]\n  # about scale\n  scale = 1\n  other = 1\n";
    let o = "[packages]\n    # about scale\n  scale = 1\n  other = 2\n";
    let t = "[packages]\n  # scale of the UI\n  scale = 1\n  other = 1\n";
    for m in clean_both_ways(b, o, t) {
        assert!(
            !m.contains("# about scale")
                && m.contains("# scale of the UI")
                && m.contains("other = 2"),
            "{m}"
        );
    }
    let t = "[packages]\n  scale = 1\n  other = 1\n";
    for m in clean_both_ways(b, o, t) {
        assert!(!m.contains("# about scale"), "{m}");
    }
}

#[test]
fn a_banner_keeps_both_rules_when_both_sides_edit_the_block() {
    let b = "[packages]\ncasks = [\n  \"firefox\",\n  \"zed\",\n]\n";
    let o = "[packages]\ncasks = [\n  # pinned for work\n  \"firefox\",\n  \"zed\",\n]\n";
    let t = "[packages]\ncasks = [\n  # ------\n  # Browsers\n  # ------\n  \"firefox\",\n  \"zed\",\n]\n";
    for m in clean_both_ways(b, o, t) {
        assert_eq!(m.matches("# ------").count(), 2, "{m}");
        assert!(
            m.contains("# pinned for work") && m.contains("# Browsers"),
            "{m}"
        );
    }
    let b = "[packages]\n# about casks\ncasks = [\"firefox\"]\nx = 1\n";
    let o = "[packages]\n# about casks\n# ours note\ncasks = [\"firefox\"]\nx = 2\n";
    let t =
        "[packages]\n# ------\n# Casks\n# ------\n# about casks\ncasks = [\"firefox\"]\nx = 1\n";
    for m in clean_both_ways(b, o, t) {
        assert_eq!(m.matches("# ------").count(), 2, "{m}");
        assert!(
            m.contains("# ------\n# Casks\n# ------\n# about casks\n# ours note\ncasks"),
            "{m}"
        );
    }
}

#[test]
fn a_comment_added_after_a_blank_line_stays_in_its_group() {
    let b = "[defaults.\"com.apple.dock\"]\nautohide = true\n\n# ---- sizes ----\n\n# about tilesize\ntilesize = 36\n";
    let o = "[defaults.\"com.apple.dock\"]\nautohide = false\n\n# ---- sizes ----\n\n# about tile size\ntilesize = 36\n";
    let t = "[defaults.\"com.apple.dock\"]\nautohide = true\n\n# sizes are in points\n# ---- sizes ----\n\n# about tilesize\ntilesize = 36\n";
    for m in clean_both_ways(b, o, t) {
        assert!(
            m.contains(
                "\n# sizes are in points\n# ---- sizes ----\n\n# about tile size\ntilesize = 36"
            ),
            "{m}"
        );
    }
}

#[test]
fn the_same_move_on_both_sides_plus_an_addition_is_not_a_conflict() {
    let b = "[dock]\nleft = [\n  \"/S\",\n  \"/M\",\n  \"/N\",\n]\n";
    let o = "[dock]\nleft = [\n  \"/M\",\n  \"/S\",\n  \"/N\",\n]\n";
    let t = "[dock]\nleft = [\n  \"/M\",\n  \"/S\",\n  \"/N\",\n  \"/X\",\n]\n";
    for m in clean_both_ways(b, o, t) {
        assert!(
            m.contains("\"/M\",\n  \"/S\",\n  \"/N\",\n  \"/X\",\n"),
            "{m}"
        );
    }
}

#[test]
fn different_moves_on_the_two_sides_still_conflict() {
    let b = "[dock]\nleft = [\"/S\", \"/M\", \"/N\"]\n";
    let o = "[dock]\nleft = [\"/M\", \"/S\", \"/N\"]\n";
    let t = "[dock]\nleft = [\"/S\", \"/N\", \"/M\", \"/X\"]\n";
    let m = merge3(b, o, t).unwrap();
    assert!(!m.conflicts.is_empty(), "{}", m.text);
}

fn both_ways(b: &str, o: &str, t: &str) -> [heimr::merge::Merged; 2] {
    [merge3(b, o, t).unwrap(), merge3(b, t, o).unwrap()]
}

const DOCK: &str = "[dock]\nleft = [\n  \"/Applications/Safari.app\",\n  \"/Applications/Mail.app\",\n  \"/Applications/Notes.app\",\n]\n";

const DOCK_MOVED: &str = "[dock]\nleft = [\n  \"/Applications/Mail.app\",\n  \"/Applications/Safari.app\",\n  \"/Applications/Notes.app\",\n]\n";

#[test]
fn a_removed_list_does_not_come_back_with_only_the_moved_entry() {
    let t = "[dock]\n";
    for m in both_ways(DOCK, DOCK_MOVED, t) {
        assert!(
            !m.conflicts.is_empty() || !m.text.contains("Safari"),
            "list removed on one side came back as:\n{}",
            m.text
        );
    }
}

#[test]
fn a_removed_entry_is_not_revived_by_a_move_on_the_other_side() {
    let t = DOCK.replace("  \"/Applications/Safari.app\",\n", "");
    for m in both_ways(DOCK, DOCK_MOVED, &t) {
        assert!(
            !m.conflicts.is_empty() || !m.text.contains("Safari"),
            "Safari removed on one side, still there, no conflict:\n{}",
            m.text
        );
    }
}

#[test]
fn prefer_never_writes_the_same_cask_twice() {
    let b = "[packages]\ncasks = [\n  \"element\",\n  \"firefox\",\n  \"zed\",\n]\n";
    let moved = "[packages]\ncasks = [\n  \"firefox\",\n  \"element\",\n  \"zed\",\n]\n";
    let changed = "[packages]\ncasks = [\n  { name = \"element\", appdir = \"/Applications/Messenger\" },\n  \"zed\",\n]\n";
    for (o, t, p) in [
        (moved, changed, Prefer::Theirs),
        (changed, moved, Prefer::Ours),
    ] {
        let m = merge3_with(b, o, t, p).unwrap();
        let v: toml::Value = m.text.parse().unwrap();
        let casks = v["packages"]["casks"].as_array().unwrap();
        let named = casks
            .iter()
            .filter(|c| {
                c.as_str() == Some("element")
                    || c.get("name").and_then(|n| n.as_str()) == Some("element")
            })
            .count();
        assert_eq!(named, 1, "{}", m.text);
    }
    let m = merge3(b, moved, changed).unwrap();
    assert!(
        !m.conflicts.iter().any(|c| c.ours == "removed"),
        "ours only moved element, conflict shows removed: {:?}",
        m.conflicts
    );
}

#[test]
fn a_deleted_comment_on_an_entry_both_sides_moved_stays_deleted() {
    let b = "[dock]\nleft = [\n  # browser\n  \"/Applications/Safari.app\", # web\n  \"/Applications/Mail.app\",\n  \"/Applications/Notes.app\",\n]\n";
    let o = DOCK_MOVED;
    let t = "[dock]\nleft = [\n  \"/Applications/Mail.app\",\n  # browser\n  \"/Applications/Safari.app\", # web\n  \"/Applications/Notes.app\",\n]\n";
    for m in both_ways(b, o, t) {
        assert!(m.conflicts.is_empty());
        assert!(
            !m.text.contains("# browser") && !m.text.contains("# web"),
            "{}",
            m.text
        );
    }
}

#[test]
fn the_same_comment_added_on_both_sides_appears_once_next_to_a_deletion() {
    let b = "[packages]\n# casks for work\n# browsers first\ncasks = [\"firefox\"]\nx = 1\n";
    let o = "[packages]\n# casks for work\n# todo: drop zed\n# browsers first\ncasks = [\"firefox\"]\nx = 2\n";
    let t = "[packages]\n# todo: drop zed\n# browsers first\ncasks = [\"firefox\"]\nx = 1\n";
    for m in both_ways(b, o, t) {
        assert_eq!(m.text.matches("# todo: drop zed").count(), 1, "{}", m.text);
    }
}

#[test]
fn a_second_merge_with_an_included_side_settles() {
    let b = "[packages]\n# a\n# b\n# c\ncasks = [\"firefox\"]\nx = 1\n";
    let o = "[packages]\n# a\n# b\n# note\n# c\ncasks = [\"firefox\"]\nx = 1\n";
    let t = "[packages]\n# a\n# c\ncasks = [\"firefox\"]\nx = 2\n";
    let m = merge3(b, o, t).unwrap();
    assert!(m.conflicts.is_empty());
    assert_eq!(m.text.matches("# note").count(), 1, "{}", m.text);
    let again = merge3(b, &m.text, o).unwrap();
    assert_eq!(again.text, m.text, "re-merge with ours changed the text");
}

#[test]
fn a_comment_line_deleted_on_one_side_stays_deleted_when_the_other_reordered_lines() {
    let b = "# about k\n# see the wiki\n# keep in sync\nk = 1\nx = 1\n";
    let o = "# see the wiki\n# keep in sync\nk = 1\nx = 2\n";
    let t = "# see the wiki\n# about k\n# keep in sync\nk = 1\nx = 1\n";
    for m in both_ways(b, o, t) {
        assert!(!m.text.contains("# about k"), "{}", m.text);
    }
}

#[test]
fn the_same_two_lines_added_in_another_order_appear_once_each() {
    let b = "x = 1\nk = 1\n";
    let o = "x = 2\n# needs brew\n# see the wiki\nk = 1\n";
    let t = "x = 1\n# see the wiki\n# needs brew\nk = 1\n";
    for m in both_ways(b, o, t) {
        assert_eq!(m.text.matches("# needs brew").count(), 1, "{}", m.text);
        assert_eq!(m.text.matches("# see the wiki").count(), 1, "{}", m.text);
    }
}

fn labeled_both_ways(b: &str, o: &str, t: &str) -> [(String, String); 2] {
    let a = merge3(b, o, t).unwrap();
    let c = merge3(b, t, o).unwrap();
    assert!(a.conflicts.is_empty() && c.conflicts.is_empty());
    [("ours=o".into(), a.text), ("ours=t".into(), c.text)]
}

fn comments(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|l| l.trim_start().starts_with('#'))
        .collect()
}

#[test]
fn a_paragraph_separator_survives_a_reorder_on_the_other_side() {
    let b = "[packages]\n# Browsers: Firefox is the default.\n#\n# Mail: Mail.app.\n#\n# Editors: Zed for notes.\n#\n# Chat: Slack.\ncasks = [\"firefox\", \"zed\"]\nx = 1\ny = 1\n";
    let o = "[packages]\n# Browsers: Firefox is the default.\n#\n# Editors: Zed for notes.\n#\n# Chat: Slack on work Macs only.\ncasks = [\"firefox\", \"zed\"]\nx = 2\ny = 1\n";
    let t = "[packages]\n# Editors: Zed for notes.\n#\n# Chat: Slack.\n#\n# Browsers: Firefox is the default.\ncasks = [\"firefox\", \"zed\"]\nx = 1\ny = 2\n";
    for (dir, m) in labeled_both_ways(b, o, t) {
        let c = comments(&m);
        assert_eq!(
            c.iter().filter(|l| l.trim() == "#").count(),
            2,
            "{dir}: a paragraph separator was lost, two paragraphs now run together:\n{m}"
        );
    }
}

#[test]
fn an_inserted_paragraph_keeps_both_separators_next_to_a_swap() {
    let b = "[packages]\n# Browsers: Firefox is the default.\n#\n# Editors: Zed for notes.\ncasks = [\"firefox\", \"zed\"]\nx = 1\ny = 1\n";
    let o = "[packages]\n# Browsers: Firefox is the default.\n#\n# Chat: Slack only on work Macs.\n#\n# Editors: Zed for notes, VS Code for work.\ncasks = [\"firefox\", \"zed\"]\nx = 2\ny = 1\n";
    let t = "[packages]\n# Editors: Zed for notes.\n#\n# Browsers: Firefox is the default.\ncasks = [\"firefox\", \"zed\"]\nx = 1\ny = 2\n";
    for (dir, m) in labeled_both_ways(b, o, t) {
        let c = comments(&m);
        assert_eq!(
            c.iter().filter(|l| l.trim() == "#").count(),
            2,
            "{dir}: a paragraph separator was lost:\n{m}"
        );
    }
}

#[test]
fn a_line_both_sides_kept_is_not_lost() {
    let b = "[t]\n# b\n# b\n# a\nk = 1\nx = 1\ny = 1\n";
    let o = "[t]\n# b\nk = 1\nx = 2\ny = 1\n";
    let t = "[t]\n# a\n# b\nk = 1\nx = 1\ny = 2\n";
    for (dir, m) in labeled_both_ways(b, o, t) {
        assert!(
            m.contains("# b"),
            "{dir}: both sides kept one `# b`, the merge kept none:\n{m}"
        );
    }
}

#[test]
fn a_line_added_above_stays_above_and_a_second_merge_settles() {
    let b = "[packages]\n# old note\n# see the wiki\ncasks = [\"firefox\"]\nx = 1\ny = 1\n";
    let o = "[packages]\n# see the wiki\n# old note\ncasks = [\"firefox\"]\nx = 2\ny = 1\n";
    let t = "[packages]\n# NOTE: work Macs only\n# old note\ncasks = [\"firefox\"]\nx = 1\ny = 2\n";
    let [(_, m_ot), (_, m_to)] = labeled_both_ways(b, o, t);
    let again = merge3(b, &m_ot, t).unwrap().text;
    assert_eq!(
        again.matches("# NOTE: work Macs only").count(),
        1,
        "merging t again into the result duplicates its line:\n{again}"
    );
    assert_eq!(
        comments(&m_ot),
        comments(&m_to),
        "the result depends on who pushed first:\nours=o:\n{m_ot}\nours=t:\n{m_to}"
    );
}

fn left_of(text: &str, machine: &str) -> Option<Vec<String>> {
    let cfg = heimr::config::Config::parse(text).unwrap();
    cfg.desired_for(machine).unwrap().dock.and_then(|d| d.left)
}

const BASE: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\", \"/Applications/Notes.app\"]\n";

const OURS_REMOVED: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work]\n";

const THEIRS_ADDED: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\", \"/Applications/Notes.app\", \"/Applications/Zed.app\"]\n";

const THEIRS_SHRUNK: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n";

const THEIRS_REFORMATTED: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\n  \"/Applications/Safari.app\", # browser\n  \"/Applications/Mail.app\",\n  \"/Applications/Notes.app\",\n]\n";

#[test]
fn prefer_theirs_keeps_the_changed_side() {
    let m = merge3_with(BASE, OURS_REMOVED, THEIRS_ADDED, Prefer::Theirs).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(left_of(&m.text, "Air").unwrap().len(), 4, "{}", m.text);
}

#[test]
fn prefer_ours_keeps_the_removal() {
    let m = merge3_with(BASE, OURS_REMOVED, THEIRS_ADDED, Prefer::Ours).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(
        left_of(&m.text, "Air").unwrap(),
        ["/Applications/Safari.app"],
        "{}",
        m.text
    );
}

#[test]
fn a_reformatted_side_still_lets_the_removal_through() {
    let m = merge3(BASE, OURS_REMOVED, THEIRS_REFORMATTED).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(
        left_of(&m.text, "Air").unwrap(),
        ["/Applications/Safari.app"],
        "{}",
        m.text
    );
}

#[test]
fn removal_against_a_shortened_side() {
    let m = merge3(BASE, OURS_REMOVED, THEIRS_SHRUNK).unwrap();
    assert!(
        m.conflicts.is_empty(),
        "one side dropped the override, the other only removed a tile from it: {:?}\n{}",
        m.conflicts,
        m.text
    );
}

#[test]
fn removal_against_a_shortened_side_mirrored() {
    let m = merge3(BASE, THEIRS_SHRUNK, OURS_REMOVED).unwrap();
    assert!(
        m.conflicts.is_empty(),
        "one side dropped the override, the other only removed a tile from it: {:?}\n{}",
        m.conflicts,
        m.text
    );
}

const THEIRS_REORDERED: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Mail.app\", \"/Applications/Safari.app\"]\n";

const THEIRS_EMPTIED: &str = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = []\n";

#[test]
fn removal_against_a_reordered_side_is_not_silent() {
    let m = merge3(BASE, OURS_REMOVED, THEIRS_REORDERED).unwrap();
    assert!(
        !m.conflicts.is_empty(),
        "a reorder on the other side vanished without a conflict:\n{}",
        m.text
    );
    heimr::config::Config::parse(&m.text).unwrap();
}

#[test]
fn removal_against_an_emptied_side() {
    let m = merge3(BASE, OURS_REMOVED, THEIRS_EMPTIED).unwrap();
    assert!(
        !m.conflicts.is_empty(),
        "an emptied side merged into a removed override without a conflict:\n{}",
        m.text
    );
    heimr::config::Config::parse(&m.text).unwrap();
}

fn render(v: &[String]) -> String {
    let parts: Vec<String> = v.iter().map(|s| format!("\"{s}\"")).collect();
    format!("left = [{}]\nk = 1\n", parts.join(", "))
}

fn parse(t: &str) -> Vec<String> {
    let v: toml::Value = t.parse().unwrap();
    v.get("left")
        .and_then(|l| l.as_array())
        .map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect())
        .unwrap_or_default()
}

fn counts(v: &[String]) -> BTreeMap<String, usize> {
    let mut m = BTreeMap::new();
    for x in v {
        *m.entry(x.clone()).or_default() += 1;
    }
    m
}

#[test]
fn spacers_by_sequence() {
    let mut rng = Rng(0x5eed);
    let mut n = 0;
    let (mut asym, mut conflicts, mut total) = (0, 0, 0);
    let mut examples: BTreeMap<String, String> = BTreeMap::new();
    for _ in 0..20000 {
        let len = rng.below(6);
        let mut base: Vec<String> = Vec::new();
        let mut pool: Vec<&str> = vec!["/A", "/B", "/C", "/D", "/E"];
        for _ in 0..len {
            if rng.below(3) == 0 {
                base.push("spacer".into());
            } else if !pool.is_empty() {
                let i = rng.below(pool.len());
                base.push(pool.remove(i).into());
            }
        }
        let mut sides = [base.clone(), base.clone()];
        for s in &mut sides {
            let ops = 1 + rng.below(2);
            for _ in 0..ops {
                if rng.below(2) == 0 || s.is_empty() {
                    let pos = rng.below(s.len() + 1);
                    if rng.below(2) == 0 {
                        s.insert(pos, "spacer".into());
                    } else {
                        n += 1;
                        s.insert(pos, format!("/N{n}"));
                    }
                } else {
                    let pos = rng.below(s.len());
                    s.remove(pos);
                }
            }
        }
        let (b, o, t) = (render(&base), render(&sides[0]), render(&sides[1]));
        let m1 = merge3(&b, &o, &t).unwrap();
        let m2 = merge3(&b, &t, &o).unwrap();
        total += 1;
        if !m1.conflicts.is_empty() || !m2.conflicts.is_empty() {
            conflicts += 1;
            continue;
        }
        let (r1, r2) = (parse(&m1.text), parse(&m2.text));
        if counts(&r1) != counts(&r2) {
            asym += 1;
            examples
                .entry("asymmetric counts".into())
                .or_insert(format!(
                    "base {base:?}\nours {:?}\ntheirs {:?}\no/t {r1:?}\nt/o {r2:?}",
                    sides[0], sides[1]
                ));
        }
    }
    assert_eq!(
        asym,
        0,
        "total {total} conflicts {conflicts} asymmetric {asym}\n{:?}",
        examples.iter().take(3).collect::<Vec<_>>()
    );
}

#[test]
fn two_deletions_of_same_named_entries_never_silently_keep_one() {
    let base = "[packages]\nappstore = [\n  { name = \"Keynote\", id = 409183694 },\n  { name = \"Keynote\", id = 361285480 },\n]\n";
    let ours = "[packages]\nappstore = [\n  { name = \"Keynote\", id = 361285480 },\n]\n";
    let theirs = "[packages]\nappstore = [\n  { name = \"Keynote\", id = 409183694 },\n]\n";
    let m = heimr::merge::merge3(base, ours, theirs).unwrap();
    assert!(
        !m.conflicts.is_empty() || !m.text.contains("Keynote"),
        "both entries were deleted, one on each side, yet the merge keeps one:\n{}",
        m.text
    );
}

#[test]
fn removing_a_dock_override_against_an_addition_is_a_conflict() {
    let base = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\", \"/Applications/Notes.app\"]\n";
    let ours = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\", \"/Applications/Notes.app\"]\n\n[profile.work]\n";
    let theirs = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\", \"/Applications/Notes.app\", \"/Applications/Zed.app\"]\n";
    let m = heimr::merge::merge3(base, ours, theirs).unwrap();
    assert_eq!(
        m.conflicts.len(),
        1,
        "a removed Dock side against a changed one is a conflict:\n{}",
        m.text
    );
}

#[test]
fn a_removed_dock_side_the_other_side_left_alone_just_goes() {
    let base = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n";
    let ours = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\"]\n\n[profile.work]\n";
    let theirs = "[machine.Air]\nprofiles = [\"work\"]\n\n[dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Zed.app\"]\n\n[profile.work.dock]\nleft = [\"/Applications/Safari.app\", \"/Applications/Mail.app\"]\n";
    let m = heimr::merge::merge3(base, ours, theirs).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}\n{}", m.conflicts, m.text);
    let cfg = heimr::config::Config::parse(&m.text).unwrap();
    let left = cfg
        .desired_for("Air")
        .unwrap()
        .dock
        .and_then(|d| d.left)
        .unwrap_or_default();
    assert_eq!(
        left,
        ["/Applications/Safari.app", "/Applications/Zed.app"],
        "{}",
        m.text
    );
}

const APP_BASE: &str = "[machine.Air]\n\n[apps.tool]\ndomain = \"dev.tool\"\n\n[apps.tool.values]\nsize = 1\ncolor = \"red\"\n";

const APP_GONE: &str = "[machine.Air]\n";

const APP_CHANGED: &str = "[machine.Air]\n\n[apps.tool]\ndomain = \"dev.tool\"\n\n[apps.tool.values]\nsize = 2\ncolor = \"red\"\n";

#[test]
fn an_app_removed_on_one_side_and_changed_on_the_other_is_decided_whole() {
    for (ours, theirs, keeper, remover) in [
        (APP_GONE, APP_CHANGED, Prefer::Theirs, Prefer::Ours),
        (APP_CHANGED, APP_GONE, Prefer::Ours, Prefer::Theirs),
    ] {
        let kept = merge3_with(APP_BASE, ours, theirs, keeper).unwrap();
        assert!(kept.conflicts.is_empty(), "{:?}", kept.conflicts);
        for line in ["domain = \"dev.tool\"", "size = 2", "color = \"red\""] {
            assert!(kept.text.contains(line), "{line}: {}", kept.text);
        }
        heimr::config::Config::parse(&kept.text).unwrap();
        let dropped = merge3_with(APP_BASE, ours, theirs, remover).unwrap();
        assert!(dropped.conflicts.is_empty(), "{:?}", dropped.conflicts);
        assert!(!dropped.text.contains("tool"), "{}", dropped.text);
        let asked = merge3(APP_BASE, ours, theirs).unwrap();
        let paths: Vec<&str> = asked.conflicts.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["apps.tool"], "{:?}", asked.conflicts);
    }
}

#[test]
fn a_tap_removed_on_one_side_and_changed_on_the_other_keeps_its_name() {
    let base = "[tap]\nname = \"me/mac\"\nurl = \"https://a.example/mac.git\"\n\n[machine.Air]\n";
    let gone = "[machine.Air]\n";
    let moved = "[tap]\nname = \"me/mac\"\nurl = \"https://b.example/mac.git\"\n\n[machine.Air]\n";
    let kept = merge3_with(base, gone, moved, Prefer::Theirs).unwrap();
    assert!(kept.text.contains("name = \"me/mac\""), "{}", kept.text);
    assert!(kept.text.contains("b.example"), "{}", kept.text);
    let dropped = merge3_with(base, gone, moved, Prefer::Ours).unwrap();
    assert!(!dropped.text.contains("[tap]"), "{}", dropped.text);
}

#[test]
fn a_wallpaper_removed_on_one_side_and_changed_on_the_other_is_decided_whole() {
    for layer in ["", "machine.Air."] {
        let gone = "[machine.Air]\nprofiles = []\n";
        let base = format!(
            "{gone}\n[{layer}wallpaper]\nsource = \"files/a.jpg\"\npath = \"Pictures/a.jpg\"\n"
        );
        let titled = format!("{base}title = \"Cyan\"\n");
        for (ours, theirs, keeper, remover) in [
            (gone, titled.as_str(), Prefer::Theirs, Prefer::Ours),
            (titled.as_str(), gone, Prefer::Ours, Prefer::Theirs),
        ] {
            let asked = merge3(&base, ours, theirs).unwrap();
            let paths: Vec<&str> = asked.conflicts.iter().map(|c| c.path.as_str()).collect();
            assert_eq!(paths, [format!("{layer}wallpaper")]);
            assert_eq!(loaded(&base, ours, theirs, keeper), titled);
            assert_eq!(loaded(&base, ours, theirs, remover), gone);
        }
        assert_eq!(loaded(&base, gone, &base, Prefer::Neither), gone);
    }
}

const LIST_BASE: &str = "[dock]\nleft = [\"A\", \"B\", \"C\"]\n";

const LIST_MOVED: &str = "[dock]\nleft = [\"C\", \"A\", \"B\"]\n";

fn left_list(text: &str) -> Vec<String> {
    let v: toml::Value = text.parse().unwrap();
    v["dock"]["left"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_preferred_order_keeps_what_the_other_side_added_and_removed() {
    let added = "[dock]\nleft = [\"A\", \"B\", \"C\", \"D\"]\n";
    let m = merge3_with(LIST_BASE, LIST_MOVED, added, Prefer::Ours).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(left_list(&m.text), ["C", "D", "A", "B"]);
    let m = merge3_with(LIST_BASE, LIST_MOVED, added, Prefer::Theirs).unwrap();
    assert_eq!(left_list(&m.text), ["A", "B", "C", "D"]);
    let swapped = "[dock]\nleft = [\"A\", \"C\", \"D\"]\n";
    let m = merge3_with(LIST_BASE, LIST_MOVED, swapped, Prefer::Ours).unwrap();
    assert_eq!(left_list(&m.text), ["C", "D", "A"]);
    let m = merge3_with(LIST_BASE, swapped, LIST_MOVED, Prefer::Theirs).unwrap();
    assert_eq!(left_list(&m.text), ["C", "D", "A"]);
    let m = merge3(LIST_BASE, LIST_MOVED, added).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
}

#[test]
fn a_preferred_order_keeps_what_only_the_other_side_changed_in_an_entry() {
    let base = "[packages]\ncasks = [\n  \"a\",\n  \"b\", # old\n  \"c\",\n]\n";
    let moved = "[packages]\ncasks = [\n  \"b\", # old\n  \"a\", # mine\n  \"c\",\n]\n";
    let edited = "[packages]\ncasks = [\n  \"a\",\n  # why\n  \"b\", # old\n  { name = \"c\", appdir = \"/C\" }, # moved\n  \"d\",\n]\n";
    let wanted = "[packages]\ncasks = [\n  # why\n  \"b\", # old\n  \"a\", # mine\n  { name = \"c\", appdir = \"/C\" }, # moved\n  \"d\",\n]\n";
    for (ours, theirs, prefer) in [
        (moved, edited, Prefer::Ours),
        (edited, moved, Prefer::Theirs),
    ] {
        let m = merge3_with(base, ours, theirs, prefer).unwrap();
        assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
        assert_eq!(m.text, wanted, "{prefer:?}");
    }
    let both = moved.replace("\"c\"", "{ name = \"c\", appdir = \"/M\" }");
    let m = merge3_with(base, &both, edited, Prefer::Ours).unwrap();
    assert!(m.text.contains("appdir = \"/M\""), "{}", m.text);
}

#[test]
fn a_conflict_over_the_order_names_the_side_that_moved_entries() {
    let added = "[dock]\nleft = [\"A\", \"B\", \"C\", \"D\"]\n";
    let turned = "[dock]\nleft = [\"B\", \"C\", \"A\"]\n";
    let order = "the list in another order";
    let other = "other changes to the same list";
    for (ours, theirs, wanted) in [
        (LIST_MOVED, added, [order, other]),
        (added, LIST_MOVED, [other, order]),
        (
            "[dock]\nleft = [\"B\", \"A\", \"C\"]\n",
            "[dock]\nleft = [\"A\", \"C\", \"B\"]\n",
            [order, order],
        ),
        (LIST_MOVED, turned, [order, order]),
    ] {
        let m = merge3(LIST_BASE, ours, theirs).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{ours}{theirs}{:?}", m.conflicts);
        let c = &m.conflicts[0];
        assert_eq!(
            [c.ours.as_str(), c.theirs.as_str()],
            wanted,
            "{ours}{theirs}"
        );
    }
    let base = "[t]\nitems = [ { name = \"x\", v = 1 }, { name = \"x\", v = 2 } ]\n";
    let one = base.replace("v = 1", "v = 3");
    let two = base.replace("v = 2", "v = 4");
    let m = merge3(base, &one, &two).unwrap();
    assert_eq!(m.conflicts[0].ours, m.conflicts[0].theirs);
}

#[test]
fn a_value_removed_on_one_side_is_called_removed() {
    let base = "[defaults.\"dev.test\"]\na = 1\nb = 1\n";
    let gone = "[defaults.\"dev.test\"]\nb = 1\n";
    let changed = base.replace("a = 1", "a = 2");
    let sides = |ours: &str, theirs: &str| {
        let m = merge3(base, ours, theirs).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        (m.conflicts[0].ours.clone(), m.conflicts[0].theirs.clone())
    };
    assert_eq!(sides(gone, &changed), ("removed".into(), "2".into()));
    assert_eq!(sides(&changed, gone), ("2".into(), "removed".into()));
    let asked = merge3(APP_BASE, APP_GONE, APP_CHANGED).unwrap();
    assert_eq!(asked.conflicts[0].ours, "removed");
}

#[test]
fn a_preferred_reorder_keeps_both_spacers_the_other_side_added() {
    let base = "[dock]\nleft = [\"Safari\", \"Mail\", \"Notes\"]\n";
    let ours = "[dock]\nleft = [\"Mail\", \"Safari\", \"Notes\"]\n";
    let theirs = "[dock]\nleft = [\"Safari\", \"spacer\", \"Mail\", \"spacer\", \"Notes\"]\n";
    let m = merge3_with(base, ours, theirs, Prefer::Ours).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    assert_eq!(m.text.matches("\"spacer\"").count(), 2, "{}", m.text);
    for app in ["Mail", "Safari", "Notes"] {
        assert_eq!(
            m.text.matches(&format!("\"{app}\"")).count(),
            1,
            "{}",
            m.text
        );
    }
}

#[test]
fn a_preferred_reorder_keeps_the_element_it_edited_although_the_other_side_removed_it() {
    let base = "[packages]\ncasks = [\"a\", { name = \"b\", appdir = \"~/Apps\" }, \"c\"]\n";
    let ours = "[packages]\ncasks = [\"c\", \"a\", { name = \"b\", appdir = \"~/Other\" }]\n";
    let theirs = "[packages]\ncasks = [\"a\", \"c\", \"d\"]\n";
    let m = merge3_with(base, ours, theirs, Prefer::Ours).unwrap();
    assert!(m.text.contains("appdir = \"~/Other\""), "{}", m.text);
    assert!(m.text.contains("\"d\""), "{}", m.text);
}

#[test]
fn changes_on_both_sides_to_entries_that_share_a_name_are_a_conflict() {
    let base = "[t]\nitems = [ { name = \"x\", v = 1 }, { name = \"x\", v = 2 } ]\n";
    let ours = "[t]\nitems = [ { name = \"x\", v = 1 } ]\n";
    let theirs = "[t]\nitems = [ { name = \"x\", v = 2 } ]\n";
    let m = merge3(base, ours, theirs).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{}", m.text);
    assert_eq!(m.conflicts[0].path, "t.items");

    let same = "[t]\nitems = [ { v = 1 }, { v = 1 } ]\n";
    let m = merge3(
        same,
        "[t]\nitems = [ { v = 1 } ]\n",
        "[t]\nitems = [ { v = 1 }, { v = 2 } ]\n",
    )
    .unwrap();
    assert_eq!(m.conflicts.len(), 1, "{}", m.text);

    let t = merge3_with(base, ours, theirs, Prefer::Theirs).unwrap();
    assert!(t.conflicts.is_empty(), "{:?}", t.conflicts);
    assert!(
        t.text.contains("items = [{ name = \"x\", v = 2 }]"),
        "{}",
        t.text
    );
}

#[test]
fn a_preferred_dock_order_counts_spacers_from_both_sides() {
    let base = "[dock]\nleft = [\"spacer\", \"a\", \"b\", \"spacer\"]\n";
    let ours = "[dock]\nleft = [\"b\", \"spacer\", \"a\"]\n";
    let theirs = "[dock]\nleft = [\"spacer\", \"b\", \"a\", \"spacer\", \"spacer\"]\n";
    let t = merge3_with(base, ours, theirs, Prefer::Theirs).unwrap();
    assert!(t.conflicts.is_empty(), "{:?}", t.conflicts);
    let doc: DocumentMut = t.text.parse().unwrap();
    let left: Vec<&str> = doc["dock"]["left"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect();
    assert_eq!(left, ["spacer", "b", "a", "spacer"], "{}", t.text);
}

#[test]
fn a_preference_set_to_an_empty_list_conflicts_with_its_removal() {
    let base = "[machine.Air]\n\n[defaults.\"dev.editor\"]\nrecent = [\"a\"]\nk = 1\n";
    let empty = base.replace("[\"a\"]", "[]");
    let gone = base.replace("recent = [\"a\"]\n", "");
    for (ours, theirs) in [(&empty, &gone), (&gone, &empty)] {
        let merged = merge3_with(base, ours, theirs, Prefer::Neither).unwrap();
        assert_eq!(merged.conflicts.len(), 1, "{:?}", merged.conflicts);
    }
}

const NONE_SET: &str = "[defaults.\"dev.test\"]\na = 1\n";
const SET: &str = "[defaults.\"dev.test\"]\na = 1\nb = 9\n";
const RESET: &str = "[defaults.\"dev.test\"]\na = 1\n\n[defaults_reset]\n\"dev.test\" = [\"b\"]\n";

#[test]
fn a_value_set_here_and_reset_there_is_a_conflict() {
    for (ours, theirs) in [(SET, RESET), (RESET, SET)] {
        let m = merge3(NONE_SET, ours, theirs).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        assert_eq!(m.conflicts[0].path, "defaults.dev.test.b");
        let said = [m.conflicts[0].ours.as_str(), m.conflicts[0].theirs.as_str()];
        assert_eq!(
            said,
            if ours == SET {
                ["9", "reset"]
            } else {
                ["reset", "9"]
            }
        );
        let kept = merge3_with(NONE_SET, ours, theirs, Prefer::Ours).unwrap();
        assert_eq!(kept.text.trim_end(), ours.trim_end());
        let kept = merge3_with(NONE_SET, ours, theirs, Prefer::Theirs).unwrap();
        assert_eq!(kept.text.trim_end(), theirs.trim_end());
    }
}

#[test]
fn a_value_changed_here_and_reset_there_is_one_conflict() {
    let host = |text: &str| {
        text.replace("[defaults.", "[defaults_host.")
            .replace("[defaults_reset]", "[defaults_host_reset]")
    };
    let (none, set, reset) = (host(NONE_SET), host(SET), host(RESET));
    for (ours, theirs) in [(&set, &reset), (&reset, &set)] {
        let m = merge3(&none, ours, theirs).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        assert_eq!(m.conflicts[0].path, "defaults_host.dev.test.b");
        for (prefer, side) in [(Prefer::Ours, ours), (Prefer::Theirs, theirs)] {
            let kept = merge3_with(&none, ours, theirs, prefer).unwrap();
            assert_eq!(kept.text.trim_end(), side.trim_end());
        }
    }
    let plain_beside_host = format!("{NONE_SET}\n[defaults_host_reset]\n\"dev.test\" = [\"b\"]\n");
    let m = merge3(NONE_SET, SET, &plain_beside_host).unwrap();
    assert!(m.conflicts.is_empty(), "{:?}", m.conflicts);
    let changed = "[defaults.\"dev.test\"]\na = 1\nb = 10\n";
    let m = merge3(SET, changed, RESET).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
    let kept = merge3_with(SET, changed, RESET, Prefer::Ours).unwrap();
    assert_eq!(kept.text.trim_end(), changed.trim_end());
}

const MACS: &str = "[machine.Air]\n\n[machine.Pro]\n";

fn accent_reset(layer: &str) -> String {
    format!("\n[{layer}defaults_reset]\nNSGlobalDomain = [\"AppleAccentColor\"]\n")
}

fn accent_set(layer: &str, color: &str) -> String {
    format!("\n[{layer}appearance]\naccent = \"{color}\"\n")
}

fn clashing_pairs() -> Vec<[String; 5]> {
    let app = "\n[apps.Foo]\ndomain = \"dev.foo\"\n\n[apps.Foo.values]\n";
    let row = |more: &str, a: &str, b: &str, path: &str, said: &str| {
        let base = format!("{MACS}{more}");
        let sides = [a, b].map(|side| format!("{base}{side}"));
        let [one, other] = sides;
        [base, one, other, path.to_string(), said.to_string()]
    };
    let mut rows = Vec::new();
    for (at, to) in [("", ""), ("", "machine.Pro."), ("machine.Air.", "")] {
        rows.push(row(
            "",
            &accent_reset(at),
            &accent_set(to, "blue"),
            &format!("{to}appearance.accent"),
            "reset",
        ));
    }
    let reset = "\n[defaults_reset]\n\"dev.foo\" = [\"k\"]\n";
    let value = "k = 7\n";
    rows.push(row(
        &format!("{app}j = 1\n"),
        reset,
        value,
        "apps.Foo.values.k",
        "reset",
    ));
    let [system, headless] = [
        "\n[system]\nbattery_sleep = 10\n",
        "\n[headless]\nsleep = 1\n",
    ];
    let said = "10 under system.battery_sleep";
    rows.push(row("", system, headless, "headless.sleep", said));
    rows
}

#[test]
fn two_places_that_undo_each_other_are_a_conflict_of_the_two_macs() {
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    for [base, one, other, path, said] in clashing_pairs() {
        for (ours, theirs) in [(&one, &other), (&other, &one)] {
            let m = merge3(&base, ours, theirs).unwrap();
            assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
            let c = &m.conflicts[0];
            assert_eq!(c.path, path);
            let shown = if *ours == one { &c.ours } else { &c.theirs };
            assert_eq!(*shown, said, "{c:?}");
            for (prefer, side) in [(Prefer::Ours, ours), (Prefer::Theirs, theirs)] {
                let kept = loaded(&base, ours, theirs, prefer);
                assert_eq!(value(&kept), value(side), "{kept}");
            }
        }
        let both = format!("{other}{}", &one[base.len()..]);
        let far = format!("{base}\n[machine.Mini]\n");
        for prefer in EVERY {
            let kept = loaded(&base, &both, &far, prefer);
            assert!(kept.contains(&one[base.len()..]), "{kept}");
            assert!(kept.contains(&other[base.len()..]), "{kept}");
        }
    }
}

#[test]
fn a_pair_that_each_mac_settled_in_another_way_does_not_vanish() {
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    for [none, one, other, path, _] in clashing_pairs() {
        let base = format!("{other}{}", &one[none.len()..]);
        for (ours, theirs) in [(&one, &other), (&other, &one)] {
            let (_, paths) = outcome(&base, ours, theirs);
            assert_eq!(paths, [path.as_str()]);
            for (prefer, side) in [(Prefer::Ours, ours), (Prefer::Theirs, theirs)] {
                let kept = loaded(&base, ours, theirs, prefer);
                assert_eq!(value(&kept), value(side), "{kept}");
            }
        }
        for prefer in EVERY {
            assert_eq!(value(&loaded(&base, &one, &one, prefer)), value(&one));
            assert_eq!(value(&loaded(&base, &one, &none, prefer)), value(&none));
        }
    }
}

#[test]
fn a_reset_and_a_look_that_do_not_meet_are_combined() {
    let whole = |ours: &str, theirs: &str| {
        for (ours, theirs) in [(ours, theirs), (theirs, ours)] {
            for prefer in EVERY {
                let text = loaded(
                    MACS,
                    &format!("{MACS}{ours}"),
                    &format!("{MACS}{theirs}"),
                    prefer,
                );
                assert!(text.contains(ours) && text.contains(theirs), "{text}");
            }
        }
    };
    whole(&accent_reset(""), &accent_set("", "multicolor"));
    whole(
        &accent_reset("machine.Air."),
        &accent_set("machine.Pro.", "blue"),
    );
    let off = "\n[manage]\nappearance = false\n";
    whole(
        &format!("{off}{}", accent_reset("")),
        &accent_set("", "blue"),
    );
}

#[test]
fn a_profile_given_here_that_undoes_a_value_from_there_is_a_conflict() {
    let macs = |profiles: &str| {
        let reset = accent_reset("profile.work.");
        format!("[machine.Air]\n\n[machine.Pro]\nprofiles = [{profiles}]\n{reset}")
    };
    let base = macs("");
    let given = macs("\"work\"");
    let blue = format!("{base}{}", accent_set("machine.Pro.", "blue"));
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    let (_, paths) = outcome(&base, &given, &blue);
    assert_eq!(
        paths,
        ["machine.Pro.profiles", "machine.Pro.appearance.accent"]
    );
    let kept = loaded(&base, &given, &blue, Prefer::Theirs);
    assert_eq!(value(&kept), value(&blue), "{kept}");
    let kept = loaded(&base, &given, &blue, Prefer::Ours);
    assert_eq!(value(&kept), value(&given), "{kept}");
}

#[test]
fn a_profile_that_two_macs_join_is_settled_for_both() {
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    let macs = |profiles: &str, work: &str| {
        let mac = |name: &str| format!("[machine.{name}]\nprofiles = [{profiles}]\n\n");
        format!("{}{}{work}", mac("Air"), mac("Pro"))
    };
    let battery = "\n[profile.work.system]\nbattery_sleep = 10\n";
    let sleep = "\n[profile.work.headless]\nsleep = 2\n";
    for (work, more, path, met) in [
        (
            &*accent_reset("profile.work."),
            &*accent_set("", "blue"),
            "appearance.accent",
            "NSGlobalDomain AppleAccentColor is reset in profile:work and set by [appearance] accent in shared",
        ),
        (
            sleep,
            battery,
            "profile.work.system.battery_sleep",
            "[system] battery_sleep in profile:work and [headless] sleep in profile:work set the same battery value",
        ),
    ] {
        let base = macs("", work);
        let joined = macs("\"work\"", work);
        let set = format!("{base}{more}");
        for (ours, theirs) in [(&set, &joined), (&joined, &set)] {
            let m = merge3(&base, ours, theirs).unwrap();
            let paths: Vec<&str> = m.conflicts.iter().map(|c| c.path.as_str()).collect();
            assert_eq!(paths, ["machine.Air.profiles", "machine.Pro.profiles", path]);
            let reasons = ["Air", "Pro"].map(|mac| format!("With both changes, {met} for {mac}."));
            assert_eq!(m.reasons, reasons);
            for (prefer, side) in [(Prefer::Ours, ours), (Prefer::Theirs, theirs)] {
                let kept = loaded(&base, ours, theirs, prefer);
                assert_eq!(value(&kept), value(side), "{kept}");
                let m = merge3_with(&base, ours, theirs, prefer).unwrap();
                let gone = if *side == joined { vec![path] } else { Vec::new() };
                assert_eq!(m.taken_out, gone);
            }
        }
    }
}

#[test]
fn a_key_set_in_two_layers_is_named_in_both() {
    let base = "[profile.work]\n\n[machine.Air]\n\n[machine.Pro]\n";
    let [shared, own] = [("", "blue"), ("machine.Pro.", "red")].map(|(l, c)| accent_set(l, c));
    let set = format!("{base}{shared}{own}");
    let joined = base.replace("Pro]\n", "Pro]\nprofiles = [\"work\"]\n");
    let reset = format!("{joined}{}", accent_reset("profile.work."));
    let layers = ["machine.Pro.appearance.accent", "appearance.accent"];
    for (ours, theirs, prefer) in [(&set, &reset, Prefer::Theirs), (&reset, &set, Prefer::Ours)] {
        let (_, paths) = outcome(base, ours, theirs);
        assert_eq!(paths, layers);
        let mut gone = merge3_with(base, ours, theirs, prefer).unwrap().taken_out;
        gone.reverse();
        assert_eq!(gone, layers);
    }
}

#[test]
fn a_third_place_that_lets_two_values_meet_is_a_conflict() {
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    let off = |area: &str| format!("\n[manage]\n{area} = false\n");
    let battery = "\n[system]\nbattery_sleep = 10\n".to_string();
    let sleep = "\n[headless]\nsleep = 1\n".to_string();
    let own = accent_reset("machine.Air.");
    let spared = own.replace("[\"", "[\"-");
    let plain = accent_set("machine.Air.", "multicolor");
    let own_reset = "machine.Air.defaults_reset.NSGlobalDomain.AppleAccentColor";
    let blue = accent_set("", "blue");
    for (kept, third, added, paths) in [
        (
            &battery,
            off("system"),
            &sleep,
            ["manage.system", "headless.sleep"],
        ),
        (
            &blue,
            off("appearance"),
            &own,
            ["manage.appearance", own_reset],
        ),
        (&blue, off("defaults"), &own, ["manage.defaults", own_reset]),
        (
            &accent_reset(""),
            spared,
            &blue,
            [own_reset, "appearance.accent"],
        ),
        (
            &accent_reset(""),
            plain,
            &blue,
            ["machine.Air.appearance.accent", "appearance.accent"],
        ),
    ] {
        let taken_out = format!("{MACS}{kept}");
        let base = format!("{taken_out}{third}");
        let more = format!("{base}{added}");
        for (ours, theirs) in [(&taken_out, &more), (&more, &taken_out)] {
            let (_, mut found) = outcome(&base, ours, theirs);
            found.sort();
            let mut paths = paths;
            paths.sort();
            assert_eq!(found, paths, "{base}");
            for (prefer, side) in [(Prefer::Ours, ours), (Prefer::Theirs, theirs)] {
                let kept = loaded(&base, ours, theirs, prefer);
                assert_eq!(value(&kept), value(side), "{kept}");
            }
        }
    }
}

#[test]
fn an_entry_added_here_and_cancelled_there_is_a_conflict() {
    for (list, name) in [
        ("defaults_reset]\n\"com.apple.dock\"", "tilesize"),
        ("defaults_host_reset]\n\"com.apple.dock\"", "tilesize"),
        ("packages]\nformulae", "jq"),
        ("menubar]\nhide_extras", "Siri"),
        ("files]\nearly", "zshrc"),
        ("files]\nsecrets", ".npmrc"),
        ("files]\nnot_secret", "op://a/b/c"),
    ] {
        let with = |more: &str| format!("[profile.dev.{list} = [\"autohide\"{more}]\n");
        let base = with("");
        let on = with(&format!(", \"{name}\""));
        let off = with(&format!(", \"-{name}\""));
        for (ours, theirs) in [(&on, &off), (&off, &on)] {
            let asked = merge3(&base, ours, theirs).unwrap();
            assert_eq!(asked.conflicts.len(), 1, "{:?}", asked.conflicts);
            let c = &asked.conflicts[0];
            assert!(c.path.ends_with(&format!("[{name}]")), "{}", c.path);
            assert!(
                ours.contains(&c.ours) && theirs.contains(&c.theirs),
                "{c:?}"
            );
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Ours), ours);
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Theirs), theirs);
        }
        let both = with(&format!(", \"{name}\", \"-{name}\""));
        assert_eq!(loaded(&on, &on, &both, Prefer::Neither), both);
        assert_eq!(loaded(&base, &both, &on, Prefer::Neither), both);
        let other = on.replace("autohide", "other");
        assert!(loaded(&on, &off, &other, Prefer::Neither)
            .contains(&format!("[\"-{name}\", \"other\"]")));
    }
}

#[test]
fn an_entry_and_its_cancellation_are_matched_as_the_layers_match_them() {
    let slack = "{ name = \"Slack\", id = 803 }";
    for (list, entry, off, name) in [
        ("appstore", slack, "\"-803\"", "Slack"),
        ("appstore", slack, "\"-Slack\"", "Slack"),
        ("formulae", "\"jq\"", "\"-JQ\"", "jq"),
        (
            "formulae",
            "\"homebrew/core/jq\"",
            "\"-jq\"",
            "homebrew/core/jq",
        ),
        (
            "casks",
            "{ name = \"Iina\", appdir = \"/Apps\" }",
            "\"-iina\"",
            "Iina",
        ),
        ("cargo", "\"cargo_edit\"", "\"-cargo-edit\"", "cargo_edit"),
    ] {
        let with = |more: &str| format!("[packages]\n{list} = [{more}]\n");
        let (base, on, off) = (with(""), with(entry), with(off));
        for (ours, theirs) in [(&on, &off), (&off, &on)] {
            let asked = merge3(&base, ours, theirs).unwrap();
            let paths: Vec<&str> = asked.conflicts.iter().map(|c| c.path.as_str()).collect();
            assert_eq!(paths, [format!("packages.{list}[{name}]")]);
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Ours), ours);
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Theirs), theirs);
        }
    }
    let one = "[packages]\nappstore = [{ name = \"Notes\", id = 7 }]\n";
    let more = one.replace("7 }", "7 }, { name = \"Notes\", id = 8 }");
    let off = one.replace("7 }", "7 }, \"-8\"");
    assert_eq!(loaded(one, &more, &off, Prefer::Theirs), off);
    let npm = "[packages]\nnpm = []\n";
    let both = loaded(
        npm,
        &npm.replace("[]", "[\"a\"]"),
        &npm.replace("[]", "[\"-A\"]"),
        Prefer::Neither,
    );
    assert!(both.contains("\"a\"") && both.contains("\"-A\""), "{both}");
}

#[test]
fn a_reset_in_another_layer_is_no_conflict() {
    let base = "[machine.Air]\n\n[defaults.\"dev.test\"]\na = 1\n";
    let ours = format!("{base}b = 9\n");
    let theirs = "[machine.Air]\n\n[machine.Air.defaults_reset]\n\"dev.test\" = [\"b\"]\n\n[defaults.\"dev.test\"]\na = 1\n";
    let text = merged(base, &ours, theirs);
    assert!(text.contains("b = 9") && text.contains("[\"b\"]"), "{text}");
}

#[test]
fn remarks_changed_on_both_sides_are_both_kept() {
    for (base, ours, theirs, want) in [
        (
            "a = 1\n",
            "a = 1 # wide\n",
            "a = 1 # ask Kim\n",
            "a = 1 # wide # ask Kim\n",
        ),
        (
            "a = 1\n",
            "a = 1 # wide\n",
            "a = 2 # ask Kim\n",
            "a = 2 # wide # ask Kim\n",
        ),
        (
            "a = 1\n",
            "a = 2 # wide\n",
            "a = 1 # ask Kim\n",
            "a = 2 # wide # ask Kim\n",
        ),
        (
            "a = 1 # old\n",
            "a = 1\n",
            "a = 1 # ask Kim\n",
            "a = 1 # ask Kim\n",
        ),
        (
            "a = 1 # old\n",
            "a = 1\n",
            "a = 1 # old\nb = 2\n",
            "a = 1\nb = 2\n",
        ),
        (
            "a = 1\n",
            "a = 1 # wide\n",
            "a = 1 # wide # ask Kim\n",
            "a = 1 # wide # ask Kim\n",
        ),
        (
            "a = [1]\n",
            "a = [1] # wide\n",
            "a = [1, 2] # ask Kim\n",
            "a = [1, 2] # wide # ask Kim\n",
        ),
    ] {
        let text = merged(base, ours, theirs);
        assert_eq!(text, want, "{base}{ours}{theirs}");
        assert_eq!(merged(theirs, &text, theirs), text);
        assert_eq!(merged(ours, &text, ours), text);
    }
    let list = |eol: &str| format!("a = [\n  \"x\",{eol}\n  \"y\",\n]\n");
    let text = merged(&list(""), &list(" # wide"), &list(" # ask Kim"));
    assert_eq!(text, list(" # wide # ask Kim"));
}

#[test]
fn a_binary_value_is_merged_as_one_and_never_mixed_with_a_table() {
    let doc = |value: &str| format!("[defaults.\"dev.t\"]\nk = {value}\nn = 1\n");
    let one = |text: &str| format!("{{ base64 = \"{text}\" }}");
    let base = doc(&one("AP8Q"));
    let taken = merge3(&base, &base, &doc(&one("AQI="))).unwrap();
    assert_eq!(taken.text, doc(&one("AQI=")));
    let both = merge3(&base, &doc(&one("AQI=")), &doc(&one("Aw=="))).unwrap();
    assert_eq!(both.conflicts.len(), 1);
    assert_eq!(both.conflicts[0].path, "defaults.dev.t.k");
    let table = doc("{ a = 1 }");
    for (ours, theirs) in [
        (doc(&one("AQI=")), doc("{ a = 1, b = 2 }")),
        (doc("{ a = 1, b = 2 }"), doc(&one("AQI="))),
    ] {
        let mixed = merge3(&table, &ours, &theirs).unwrap();
        assert_eq!(mixed.conflicts.len(), 1, "{}", mixed.text);
        let theirs_only = merge3_with(&table, &ours, &theirs, Prefer::Theirs).unwrap();
        assert_eq!(theirs_only.text, theirs);
    }
}

#[test]
fn a_domain_with_a_key_called_base64_is_merged_key_by_key() {
    let base = "[defaults.\"dev.t\"]\nbase64 = \"a\"\n";
    let ours = "[defaults.\"dev.t\"]\nbase64 = \"b\"\n";
    let theirs = "[defaults.\"dev.t\"]\nbase64 = \"a\"\nmore = 1\n";
    let m = merge3(base, ours, theirs).unwrap();
    assert!(m.conflicts.is_empty());
    assert_eq!(m.text, "[defaults.\"dev.t\"]\nbase64 = \"b\"\nmore = 1\n");
}

#[test]
fn dates_from_both_sides_are_merged_and_keep_their_spelling() {
    let base =
        "[defaults.\"dev.t\"]\na = 1999-01-01 00:00:00Z # by hand\nb = 1999-01-01T00:00:00Z\n";
    let ours = base.replace("b = 1999", "b = 2000");
    let theirs = format!("{base}c = 2026-12-24T10:30:00+02:00\n");
    let m = merge3(base, &ours, &theirs).unwrap();
    assert!(m.conflicts.is_empty());
    assert_eq!(m.text, format!("{ours}c = 2026-12-24T10:30:00+02:00\n"));
    let other = base.replace("b = 1999", "b = 2001");
    assert_eq!(merge3(base, &ours, &other).unwrap().conflicts.len(), 1);
}

#[test]
fn a_dictionary_without_binary_data_is_still_merged_key_by_key() {
    let doc = |value: &str| format!("[defaults.\"dev.t\"]\nk = {value}\n");
    let m = merge3(
        &doc("{ a = 1, b = 1 }"),
        &doc("{ a = 2, b = 1 }"),
        &doc("{ a = 1, b = 2 }"),
    )
    .unwrap();
    assert!(m.conflicts.is_empty());
    assert_eq!(m.text, doc("{ a = 2, b = 2 }"));
}

fn clash(base: &str, ours: &str, theirs: &str) -> (String, String) {
    let doc = |value: &str| format!("[defaults.\"dev.t\"]\nk = {value}\n");
    let mut m = merge3(&doc(base), &doc(ours), &doc(theirs)).unwrap();
    assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
    let c = m.conflicts.remove(0);
    (c.ours, c.theirs)
}

#[test]
fn a_conflict_shows_binary_data_by_its_size_and_checksum() {
    let archive = |last: u8| {
        let mut bytes = b"bplist00\xd4\x01\x02\x03\x04X$versionY$archiver".to_vec();
        bytes.resize(120, 0);
        bytes.push(last);
        format!("{{ base64 = \"{}\" }}", heimr::values::encode(&bytes))
    };
    let (ours, theirs) = clash("1", &archive(1), &archive(2));
    assert!(ours.starts_with("<121 bytes, sha256 "), "{ours}");
    assert!(theirs.starts_with("<121 bytes, sha256 "), "{theirs}");
    assert_ne!(ours, theirs);
    let inside = |last| format!("[1, {{ a = {} }}]", archive(last));
    let (ours, theirs) = clash("1", &inside(1), &inside(2));
    assert!(ours.starts_with("[1, { a = <121 bytes, sha256 "), "{ours}");
    assert_ne!(ours, theirs);
    let (ours, _) = clash("1", "{ base64 = \"%\" }", "2");
    assert_eq!(ours, "{ base64 = \"%\" }");
}

#[test]
fn a_date_next_to_binary_data_is_shown_as_it_is_written() {
    let mix = |year: u32| {
        format!("[{year}-01-01T08:30:00Z, {{ seen = {year}-01-01T08:30:00Z }}, {{ base64 = \"AP8Q\" }}]")
    };
    let (ours, theirs) = clash("1", &mix(2025), &mix(2027));
    assert!(ours.starts_with("[2025-01-01T08:30:00Z, "), "{ours}");
    assert!(theirs.starts_with("[2027-01-01T08:30:00Z, "), "{theirs}");
    assert!(!format!("{ours}{theirs}").contains("private"), "{ours}");
}

#[test]
fn a_conflict_shows_binary_data_written_as_its_own_section() {
    let table = |text: &str| format!("[defaults.\"dev.t\".k]\nbase64 = \"{text}\"\n");
    let m = merge3(&table("AP8Q"), &table("AQI="), &table("Aw==")).unwrap();
    assert_eq!(m.conflicts[0].ours, "<2 bytes 0102>");
    assert_eq!(m.conflicts[0].theirs, "<1 byte 03>");
}

#[test]
fn a_conflict_between_long_values_shows_where_they_part() {
    let long = |end: &str| format!("\"{}{end}\"", "x".repeat(80));
    let (ours, theirs) = clash("1", &long("one"), &long("two"));
    assert_eq!(ours, "…xxxxxxxxxxone\"");
    assert_eq!(theirs, "…xxxxxxxxxxtwo\"");
    let (ours, theirs) = clash("1", &long("one"), "\"short\"");
    assert_eq!(ours, format!("\"{}…", "x".repeat(58)));
    assert_eq!(theirs, "\"short\"");
}

#[test]
fn services_merge_the_way_formulae_do() {
    let sides = [
        (
            "[\"redis\"]",
            "[\"nginx\", \"redis\"]",
            "[\"Nginx\", \"redis\"]",
        ),
        ("[\"redis\"]", "[\"-redis\"]", "[\"redis\", \"tor\"]"),
        ("[]", "[\"redis\"]", "[\"-redis\"]"),
        ("[]", "[\"redis\"]", "[\"-Redis\"]"),
    ];
    let lines = |list: &str| format!("[packages]\nformulae = {list}\n");
    for (base, ours, theirs) in sides {
        let of = |text: String, services: bool| match services {
            true => text.replace("[packages]\nformulae", "[services]\nbrew"),
            false => text,
        };
        let run = |services: bool| {
            let side = |list: &str| of(lines(list), services);
            let m = merge3(&side(base), &side(ours), &side(theirs)).unwrap();
            (m.text, m.conflicts.len())
        };
        let (packages, conflicts) = run(false);
        assert_eq!(
            run(true),
            (of(packages, true), conflicts),
            "{ours} {theirs}"
        );
    }
}

#[test]
fn default_apps_of_two_macs_combine_per_kind() {
    let base = "[default_apps]\nmail = \"Mail\"\n\".md\" = \"TextEdit\"\n";
    let ours = "[default_apps]\nmail = \"Mail\"\n\".md\" = \"Nova\"\n\"ssh:\" = \"Terminal\"\n";
    let theirs = "[default_apps]\nmail = \"Orion\"\n\".md\" = \"TextEdit\"\n";
    let text = merged(base, ours, theirs);
    for line in [
        "mail = \"Orion\"",
        "\".md\" = \"Nova\"",
        "\"ssh:\" = \"Terminal\"",
    ] {
        assert!(text.contains(line), "{text}");
    }
}

#[test]
fn a_dictionary_removed_on_one_side_and_changed_on_the_other_is_decided_whole() {
    let rest = "[machine.Air]\nprofiles = []\n\n[apps.demo]\nname = \"Demo\"\n";
    let small = "{ home = \"allow\", work = \"allow\" }";
    let cases = [
        (
            small,
            "{ home = \"allow\", work = \"allow\", guest = \"deny\" }",
        ),
        ("{ a = 1, b = 2 }", "{ a = 1, b = 3 }"),
        ("{ a = { x = 1, y = 1 } }", "{ a = { x = 1, y = 2 } }"),
        (small, "{ home = \"allow\" }"),
    ];
    for domain in [
        "defaults.\"dev.test\"",
        "defaults_host.\"dev.test\"",
        "machine.Air.defaults.\"dev.test\"",
        "apps.demo.values",
    ] {
        for (before, after) in cases {
            for left in ["", "Window = 1\n"] {
                let doc = |value: &str| format!("{rest}\n[{domain}]\nRules = {value}\n{left}");
                let (base, changed) = (doc(before), doc(after));
                let gone = match left {
                    "" => rest.to_string(),
                    left => format!("{rest}\n[{domain}]\n{left}"),
                };
                for (ours, theirs, keeper, remover) in [
                    (&gone, &changed, Prefer::Theirs, Prefer::Ours),
                    (&changed, &gone, Prefer::Ours, Prefer::Theirs),
                ] {
                    let (_, paths) = outcome(&base, ours, theirs);
                    let path = format!("{}.Rules", domain.replace('"', ""));
                    assert_eq!(paths, [path], "{ours}\n{theirs}");
                    let value = |text: &str| text.parse::<toml::Table>().unwrap();
                    let kept = merge3_with(&base, ours, theirs, keeper).unwrap();
                    assert_eq!(value(&kept.text), value(&changed));
                    let dropped = merge3_with(&base, ours, theirs, remover).unwrap();
                    assert_eq!(value(&dropped.text), value(&gone));
                }
                assert_eq!(merged(&base, &gone, &base), gone);
                let other = format!("{base}\n[machine.Pro]\n");
                assert!(!merged(&base, &other, &gone).contains("Rules"));
                assert!(!merged(&base, &gone, &other).contains("Rules"));
            }
        }
    }
}

const TEAL: &str = "{ source = \"system\", path = \"/System/Teal.png\" }";

const BLACK: &str = "{ source = \"system\", path = \"/System/Black.png\" }";

const HARBOR: &str = "{ source = \"file\", path = \"Pictures/harbor.png\" }";

const LINKED: &str = "{ source = \"url\", url = \"https://example.com/p.jpg\", sha256 = \"0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f\" }";

#[test]
fn two_different_desktop_pictures_are_never_mixed() {
    let inline = |layer: &str, value: &str| match layer {
        "" => format!("wallpaper = {value}\n\n[machine.Air]\n"),
        layer => format!("[{layer}]\nwallpaper = {value}\n"),
    };
    let header = |layer: &str, value: &str| {
        let keys = value.trim_matches(['{', '}', ' ']).replace(", ", "\n");
        let dot = if layer.is_empty() { "" } else { "." };
        format!("[machine.Air]\n\n[{layer}{dot}wallpaper]\n{keys}\n")
    };
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    for layer in ["", "machine.Air"] {
        let dot = if layer.is_empty() { "" } else { "." };
        let none = "[machine.Air]\n".to_string();
        for base in [inline(layer, TEAL), none] {
            for (here, there) in [(BLACK, HARBOR), (BLACK, LINKED), (LINKED, HARBOR)] {
                for theirs in [inline(layer, there), header(layer, there)] {
                    let ours = inline(layer, here);
                    let (_, paths) = outcome(&base, &ours, &theirs);
                    assert_eq!(paths, [format!("{layer}{dot}wallpaper")]);
                    let local = loaded(&base, &ours, &theirs, Prefer::Ours);
                    assert_eq!(value(&local), value(&ours));
                    let remote = loaded(&base, &ours, &theirs, Prefer::Theirs);
                    assert_eq!(value(&remote), value(&theirs));
                }
            }
            for prefer in EVERY {
                let (one, other) = (inline(layer, BLACK), inline(layer, HARBOR));
                assert_eq!(loaded(&base, &one, &one, prefer), one);
                let far = format!("{base}\n[machine.Pro]\n");
                let taken = loaded(&base, &far, &other, prefer);
                assert!(taken.contains(HARBOR), "{taken}");
            }
        }
    }
}

#[test]
fn the_same_picture_with_and_without_a_checksum_is_no_conflict() {
    let sum = |digit: &str| format!(", sha256 = \"{}\"", digit.repeat(64));
    let file = |name: &str| format!("source = \"file\", path = \"wallpaper/{name}.png\"");
    let web = |name: &str| format!("source = \"url\", url = \"https://example.com/{name}.png\"");
    let inline = |value: String| format!("wallpaper = {{ {value} }}\n\n[machine.Air]\n");
    let header = |value: String| {
        let keys = value.replace(", ", "\n");
        format!("[machine.Air]\n\n[wallpaper]\n{keys}\n")
    };
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    for picture in [&file as &dyn Fn(&str) -> String, &web] {
        let (old, new) = (picture("a"), picture("b"));
        let none = "[machine.Air]\n".to_string();
        let summed = |digit: &str| inline(format!("{old}{}", sum(digit)));
        let bases = [none, inline(old.clone()), summed("1"), summed("2")];
        let shapes = [&inline as &dyn Fn(String) -> String, &header];
        for (base, shape) in bases.iter().flat_map(|b| shapes.map(|s| (b, s))) {
            let (plain, summed) = (inline(new.clone()), shape(format!("{new}{}", sum("2"))));
            for (ours, theirs) in [(&plain, &summed), (&summed, &plain)] {
                for prefer in EVERY {
                    let text = loaded(base, ours, theirs, prefer);
                    assert_eq!(value(&text), value(&summed), "{base}{text}");
                    assert_eq!(loaded(ours, ours, &text, prefer), text);
                }
            }
            let other = shape(format!("{new}{}", sum("3")));
            let (_, paths) = outcome(base, &summed, &other);
            assert_eq!(paths.len(), 1, "{paths:?}");
            let apart = shape(format!("{}{}", picture("c"), sum("2")));
            let (_, paths) = outcome(base, &plain, &apart);
            assert_eq!(paths, ["wallpaper"]);
        }
    }
}

#[test]
fn a_menu_extra_hidden_here_and_shown_there_is_a_conflict() {
    let extras = |layer: &str, list: &str| {
        format!("[machine.Air]\n\n[{layer}menubar]\nclock_seconds = true\n{list}")
    };
    let shown = "show_extras = [\"Bluetooth\"]\n";
    let hidden = "hide_extras = [\"Bluetooth\"]\n";
    let value = |text: &str| text.parse::<toml::Table>().unwrap();
    for layer in ["", "machine.Air."] {
        let base = extras(layer, "");
        let (show, hide) = (extras(layer, shown), extras(layer, hidden));
        for (ours, theirs) in [(&show, &hide), (&hide, &show)] {
            let (_, paths) = outcome(&base, ours, theirs);
            assert_eq!(paths, [format!("{layer}menubar.Bluetooth")]);
            let local = merge3_with(&base, ours, theirs, Prefer::Ours).unwrap();
            assert_eq!(value(&local.text), value(ours), "{}", local.text);
            let remote = merge3_with(&base, ours, theirs, Prefer::Theirs).unwrap();
            assert_eq!(value(&remote.text), value(theirs), "{}", remote.text);
        }
        let switched = merged(&show, &hide, &format!("{show}\n[machine.Pro]\n"));
        assert!(!switched.contains("show_extras"), "{switched}");
        let wifi = extras(layer, "show_extras = [\"WiFi\"]\n");
        let both = merged(&base, &hide, &wifi);
        assert!(both.contains("WiFi") && both.contains("Bluetooth"));
    }
    let base = extras("", "");
    let here = extras("", shown);
    let there = format!("{base}\n[machine.Air.menubar]\n{hidden}");
    let apart = merged(&base, &here, &there);
    assert!(apart.contains(shown) && apart.contains(hidden), "{apart}");
}

#[test]
fn a_combined_file_keeps_line_ends_and_byte_order_mark() {
    let base = "[defaults.\"dev.a\"]\nk = 1\n\n[defaults.\"dev.b\"]\nk = 1\n";
    let ours = base.replacen("k = 1", "k = 2", 1);
    let theirs = format!("{base}l = 3\n");
    let want = format!("{ours}l = 3\n");
    for mark in ["", "\u{feff}"] {
        for end in ["\n", "\r\n"] {
            let laid = |text: &str| format!("{mark}{}", text.replace('\n', end));
            let text = merged(&laid(base), &laid(&ours), &laid(&theirs));
            assert_eq!(text, laid(&want));
        }
    }
}

#[test]
fn two_different_taps_are_never_mixed() {
    let tap = |name: &str, url: &str| {
        let url = if url.is_empty() {
            String::new()
        } else {
            format!("url = \"https://{url}.example/mac.git\"\n")
        };
        format!("[tap]\nname = \"me/{name}\"\n{url}\n[machine.Air]\n")
    };
    let base = tap("mac", "a");
    for (ours, theirs, path) in [
        (tap("other", "a"), tap("mac", "c"), "tap"),
        (tap("other", "a"), tap("third", "c"), "tap"),
        (tap("other", ""), tap("mac", "c"), "tap"),
        (tap("mac", "b"), tap("mac", "c"), "tap.url"),
        (tap("other", "a"), tap("third", "a"), "tap.name"),
    ] {
        for (ours, theirs) in [(&ours, &theirs), (&theirs, &ours)] {
            let (_, paths) = outcome(&base, ours, theirs);
            assert_eq!(paths, [path], "{ours}{theirs}");
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Ours), ours);
            assert_eq!(&loaded(&base, ours, theirs, Prefer::Theirs), theirs);
        }
    }
    let far = format!("{base}\n[machine.Pro]\n");
    let (text, paths) = outcome(&base, &far, &tap("mac", "c"));
    assert!(paths.is_empty() && text.contains("https://c."), "{text}");
}

#[test]
fn a_conflict_over_a_section_shows_its_values() {
    let shown = |base: &str, ours: &str, theirs: &str| {
        let m = merge3(base, ours, theirs).unwrap();
        assert_eq!(m.conflicts.len(), 1, "{:?}", m.conflicts);
        let c = &m.conflicts[0];
        format!("{}: {} against {}", c.path, c.ours, c.theirs)
    };
    let header = |path: &str| format!("[wallpaper]\nsource = \"system\"\npath = \"{path}\"\n");
    let inline = |path: &str| format!("wallpaper = {{ source = \"system\", path = \"{path}\" }}\n");
    for picture in [&header as &dyn Fn(&str) -> String, &inline] {
        let said = shown(&picture("/Teal"), &picture("/Black"), &picture("/Cyan"));
        assert_eq!(said, "wallpaper.path: \"/Black\" against \"/Cyan\"");
    }
    let linked =
        "[wallpaper]\n# from the web\nsource = \"url\"\nurl = \"https://a.example\" # mine\n";
    assert_eq!(
        shown(&header("/Teal"), &header("/Black"), linked),
        "wallpaper: { source = \"system\", path = \"/Black\" } against { source = \"url\", url = \"https://a.example\" }"
    );
    let rules = |n: u8| format!("[defaults.\"com.x\".Rules]\n# why\na = {n}\nb = 2 # two\n");
    assert_eq!(
        shown(&rules(1), "", &rules(3)),
        "defaults.com.x.Rules: removed against { a = 3, b = 2 }"
    );
    let air = |list: &str| format!("[machine.Pro]\n\n[machine.Air]\nprofiles = [{list}]\n");
    assert_eq!(
        shown(&air(""), "[machine.Pro]\n", &air("\"work\"")),
        "machine.Air: removed against a table"
    );
}
