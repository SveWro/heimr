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
    let t = "[dock]\nleft = [\n  \"/Applications/Mail.app\",\n  \"/Applications/Safari.app\",\n  \"/Applications/Notes.app\"\n  # Notes stays last\n]\n";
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
    let t = "[dock]\nleft = [\n  \"/M\",\n  \"/S\",\n  \"/N\",\n  # Notes stays last\n]\n";
    for n in [outcome(b, o, t), outcome(b, t, o)] {
        assert!(n.1.is_empty(), "{:?}", n.1);
        assert!(n.0.contains("# Notes stays last"), "{}", n.0);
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
        "ours only moved element, conflict says removed: {:?}",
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
