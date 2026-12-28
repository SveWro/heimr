use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::hook::{self, HookState};
use heimr::system::System;
use std::path::{Path, PathBuf};

const HOOK: &str = "/repo/.git/hooks/pre-commit";

fn setup(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output("git -C /repo rev-parse --git-path hooks", 0, ".git/hooks\n");
    sys.set_output("git -C /repo ls-files -- heimr.toml", 0, "");
    sys.set_output_prefix("git -C /repo diff --cached --raw", 0, "");
    sys
}

#[test]
fn installs_updates_and_removes_its_own_hook() {
    let sys = setup("[machine.TestMac]\n");
    let file = hook::install(
        &sys,
        Path::new("/repo"),
        "/Users/test/.cargo/bin/heimr",
        None,
    )
    .unwrap();
    assert_eq!(file, PathBuf::from(HOOK));
    let text = sys.file_text(Path::new(HOOK)).unwrap();
    assert!(text.starts_with("#!/bin/sh\n"), "{text}");
    assert!(text.contains("check --staged"), "{text}");
    assert!(
        text.contains("heimr=/Users/test/.cargo/bin/heimr"),
        "{text}"
    );
    assert_eq!(hook::state(&sys, Path::new(HOOK)).unwrap(), HookState::Ours);
    hook::install(&sys, Path::new("/repo"), "/opt/homebrew/bin/heimr", None).unwrap();
    assert!(sys
        .file_text(Path::new(HOOK))
        .unwrap()
        .contains("heimr=/opt/homebrew/bin/heimr"));
    assert_eq!(hook::uninstall(&sys, Path::new("/repo")).unwrap(), 0);
    assert!(sys.file(Path::new(HOOK)).is_none());
}

#[test]
fn a_binary_path_with_spaces_is_quoted() {
    let text = hook::script("/Users/some one/bin/heimr", "", None);
    assert!(text.contains("heimr='/Users/some one/bin/heimr'"), "{text}");
    assert!(text.contains("repo=\"$root\"\n"), "{text}");
    let nested = hook::script("/bin/heimr", "config/my mac/", None);
    assert!(
        nested.contains("repo=\"$root\"/'config/my mac'\n"),
        "{nested}"
    );
}

#[test]
fn a_hook_of_your_own_is_never_touched() {
    let sys = setup("[machine.TestMac]\n");
    sys.add_file(Path::new(HOOK), b"#!/bin/sh\nnpm test\n");
    let err = hook::install(&sys, Path::new("/repo"), "/bin/heimr", None).unwrap_err();
    assert!(
        format!("{err}")
            .contains("heimr --repo \"$(git rev-parse --show-toplevel)\" check --staged"),
        "{err}"
    );
    assert_eq!(
        sys.file_text(Path::new(HOOK)).unwrap(),
        "#!/bin/sh\nnpm test\n"
    );
    assert_eq!(hook::uninstall(&sys, Path::new("/repo")).unwrap(), 1);
    assert!(sys.file(Path::new(HOOK)).is_some());
    sys.add_file(
        Path::new(HOOK),
        b"#!/bin/sh\nnpm test\nheimr check --staged\n",
    );
    assert!(hook::install(&sys, Path::new("/repo"), "/bin/heimr", None).is_ok());
    assert!(hook::describe(&sys, Path::new("/repo"), None).contains("calls heimr"));
}

#[test]
fn a_hook_without_the_state_file_of_this_mac_is_named() {
    let sys = setup("[machine.TestMac]\n");
    let repo = Path::new("/repo");
    let own = || Some(PathBuf::from("/Users/test/own.json"));
    let install = |state| hook::install(&sys, repo, "/bin/heimr", state);
    let line = "heimr --repo \"$(git rev-parse --show-toplevel)\" --state /Users/test/own.json check --staged";
    let fine = "installed, every commit in this clone is checked";
    for (written, now, fits) in [
        (None, own(), false),
        (own(), None, false),
        (own(), own(), true),
    ] {
        install(written).unwrap();
        let told = hook::describe(&sys, repo, now.clone());
        assert_eq!(told == fine, fits, "{told}");
        assert_eq!(told.contains("`heimr hook install` writes it again"), !fits);
        install(now.clone()).unwrap();
        assert_eq!(hook::describe(&sys, repo, now), fine);
    }
    for (called, fits) in [
        ("heimr check --staged", false),
        ("heimr --state \"$HOME/own.json\" check --staged", true),
        ("HEIMR_STATE=~/own.json heimr check --staged", true),
        (line, true),
    ] {
        let text = format!("#!/bin/sh\nnpm test\n{called}\n");
        sys.add_file(Path::new(HOOK), text.as_bytes());
        assert!(install(None).is_ok());
        let way = format!(
            "without the state file of this Mac; put this line in place of that call: {line}"
        );
        let told = hook::describe(&sys, repo, own());
        assert_eq!(told.contains(&way), !fits, "{called}: {told}");
        let done = install(own());
        assert_eq!(done.is_ok(), fits, "{called}");
        assert!(done.map_or_else(|e| e.to_string().contains(&way), |_| true));
        assert_eq!(sys.file_text(Path::new(HOOK)), Some(text));
    }
}

#[test]
fn a_shared_hooks_folder_is_left_alone() {
    let sys = setup("[machine.TestMac]\n");
    sys.set_output(
        "git -C /repo config --get core.hooksPath",
        0,
        "/Users/test/.githooks\n",
    );
    let err = hook::install(&sys, Path::new("/repo"), "/bin/heimr", None).unwrap_err();
    assert!(format!("{err}").contains("core.hooksPath"), "{err}");
    assert!(!sys.calls().iter().any(|c| c.starts_with("write")));
}

#[test]
fn relative_places_from_git_become_full_paths() {
    let sys = setup("[machine.TestMac]\n");
    hook::anchor_worktree(&sys);
    assert_eq!(sys.env_var("GIT_DIR"), None);
    sys.set_output("git -C . rev-parse --show-toplevel", 0, "/top\n");
    sys.set_output("git -C . rev-parse --absolute-git-dir", 0, "/top/.git\n");
    let expected = [
        ("GIT_WORK_TREE", ".", "/top"),
        ("GIT_DIR", ".git", "/top/.git"),
        ("GIT_INDEX_FILE", ".git/index", "/top/.git/index"),
    ];
    for (name, given, _) in expected {
        sys.set_env(name, given);
    }
    hook::anchor_worktree(&sys);
    for (name, _, full) in expected {
        assert_eq!(sys.env_var(name).as_deref(), Some(full), "{name}");
    }
}

#[test]
fn staged_config_is_checked_for_every_machine() {
    let sys = setup("[machine.TestMac]\n\n[machine.Other]\n");
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 0);
    sys.set_output(
        "git -C /repo show :./heimr.toml",
        0,
        "[machine.TestMac]\n\n[machine.Other]\nprofiles = [\"gone\"]\n",
    );
    assert_eq!(
        heimr::commands::check(&ctx, true).unwrap(),
        1,
        "the working copy is fine, the staged file is not"
    );
    assert_eq!(heimr::commands::check(&ctx, false).unwrap(), 0);
    sys.set_output("git -C /repo show :./heimr.toml", 0, "not [ toml\n");
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 1);
}

#[test]
fn staged_values_are_checked_like_those_on_disk() {
    let good = "[machine.TestMac]\n";
    let sys = setup(good);
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    let staged = |rest: &str| {
        let text = format!("{good}\n{rest}\n");
        sys.set_output("git -C /repo show :./heimr.toml", 0, text);
        heimr::commands::check(&ctx, true).unwrap()
    };
    assert_eq!(staged("[system]\nfirewall = true"), 0);
    for wrong in [
        "[system]\nfirewall = \"yes\"",
        "[system]\nfirewal = true",
        "[default_apps]\nmd = \"x\"",
        "[services]\nbrew = [\"a/b/c\"]",
        "[headless]\nsleep = \"x\"",
        "[appearance]\ndark = 3",
        "[files]\ndir = \"../out\"",
        "[automation]\nauto_apply = [\"nothing\"]",
        "[capture]\ndock = \"nowhere\"",
        "[heimr]\nrequires = \"soon\"",
        "[apps.Notes.values]\na = 1",
    ] {
        assert_eq!(staged(wrong), 1, "{wrong}");
        assert_eq!(heimr::commands::check(&ctx, false).unwrap(), 0);
    }
}

#[test]
fn a_staged_heimr_toml_that_is_a_link_is_refused() {
    let sys = setup("[machine.TestMac]\n");
    let ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .unwrap();
    sys.set_output("git -C /repo show :./heimr.toml", 0, "#/../../private");
    let listed = "git -C /repo ls-files -s -z --full-name -- :(top)";
    sys.set_output(listed, 0, "100644 aaaaaaa 0\theimr.toml\0");
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 0);
    sys.set_output(listed, 0, "120000 aaaaaaa 0\theimr.toml\0");
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 1);
    let above = "100644 aaaaaaa 0\tb/mac/heimr.toml\x00120000 aaaaaaa 0\tB/MAC\0";
    sys.set_output(listed, 0, above);
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 0);
    sys.set_output("git -C /repo rev-parse --show-prefix", 0, "b/mac/\n");
    assert_eq!(heimr::commands::check(&ctx, true).unwrap(), 1);
}

#[test]
fn a_hook_line_is_recognized_the_same_way_everywhere() {
    use heimr::hook::{calls_heimr, own_line};
    assert!(calls_heimr(&own_line("", None)));
    assert!(calls_heimr(&own_line("config/", None)));
    assert!(calls_heimr("  heimr check --staged || exit 1"));
    assert!(!calls_heimr("# heimr check --staged"));
    assert!(!calls_heimr("npm run check --staged"));
    for calls in [
        "if ! heimr check --staged; then exit 1; fi",
        "[ -f heimr.toml ] && exec /opt/homebrew/bin/heimr check --staged",
        "NO_COLOR=1 heimr check --staged 2>&1 | tail -5",
        "out=$(\"$heimr\" --repo \"$repo\" check --staged 2>&1) || exit 1",
        "out=\"$(\"${HEIMR}\" check --staged)\"",
        "timeout 60 heimr \\\n  check --staged # don't skip",
        "echo checking; heimr check --staged",
        "sh -c 'cd config && heimr check --staged'",
        "echo '#'; heimr check --staged",
        "heimr --repo $(git rev-parse --show-toplevel) check --staged",
        "\"$(command -v heimr)\" check --staged || exit 1",
        "$(which heimr 2>/dev/null || echo /opt/homebrew/bin/heimr) check --staged",
        "`command -v heimr` check --staged",
        "out=\"`heimr check --staged 2>&1`\" || exit 1",
        "\"${HEIMR:-heimr}\" check --staged",
        "${BIN:-/opt/homebrew/bin/heimr} check --staged",
        "\"${BIN:-$(command -v heimr)}\" check --staged",
        ": \"${BIN:=heimr}\"\n\"$BIN\" check --staged",
        "HEIMR_BIN=/opt/homebrew/bin/heimr\n$HEIMR_BIN check --staged",
        "export BIN=\"$HOME/.cargo/bin/heimr\"\nif ! \"${BIN}\" check --staged; then exit 1; fi",
        "BIN=\nBIN=$(command -v heimr)\nsh -c \"$BIN check --staged\"",
        "HEIMR=$(find_it)\n$HEIMR check --staged",
        "run='heimr check --staged'\nif ! $run; then exit 1; fi",
        "run='heimr check --staged'\neval \"$run\"",
        "options='check --staged'\nheimr $options",
        "cat <<EOF\nDon't skip this\nEOF\nheimr check --staged || exit 1",
        "cat <<-'END' >&2; heimr check --staged\n\tIt's `quoted\n\tEND\n",
        "cat <<A <<\"B\"\nisn't\nA\nwon't\nB\nheimr check --staged",
        "bits=$((1 << 2))\nheimr check --staged",
        "grep -q . <<<\"$text\"\nheimr check --staged",
        "sh <<EOF || exit 1\nheimr check --staged\nEOF",
        "heimr check --staged>/dev/null",
    ] {
        assert!(calls_heimr(calls), "{calls}");
    }
    for only_says in [
        "echo \"remember: heimr check --staged\"",
        "echo heimr check --staged",
        "if true; then printf '%s' heimr check --staged; fi",
        "npm test # heimr check --staged",
        "npm test; # then heimr check --staged",
        "heimr status; npm run check --staged",
        "sh -c 'echo heimr check --staged'",
        "message='run heimr check --staged first'",
        "message='run heimr check --staged first'\necho \"$message\"",
        "message='run heimr check --staged first'\nwarn \"$message\"",
        "cat <<EOF\nTip: heimr check --staged\nEOF",
        "cat <<EOF\nheimr check --staged\nEOF\nnpm test",
        "cat >&2 <<-'END'\n\theimr check --staged\n\tEND\nnpm test",
        "text=$(cat <<EOF\nheimr check --staged\nEOF\n)",
        "echo >&2 run heimr check --staged first",
        "echo \"$(command -v heimr) check --staged\"",
        "BIN=/opt/homebrew/bin/heimr\necho $BIN check --staged",
        "BIN=/opt/homebrew/bin/other\n$BIN check --staged",
        "HEIMR=/opt/homebrew/bin/heimr check --staged",
        "\"$(command -v npm)\" check --staged",
        "again='eval $again now'\n$again",
    ] {
        assert!(!calls_heimr(only_says), "{only_says}");
    }
}

#[test]
fn a_shared_hooks_folder_that_calls_heimr_is_named() {
    let sys = setup("[machine.TestMac]\n");
    sys.set_output(
        "git -C /repo config --get core.hooksPath",
        0,
        "~/.githooks\n",
    );
    let repo = Path::new("/repo");
    assert!(
        hook::describe(&sys, repo, None).starts_with("not available"),
        "{}",
        hook::describe(&sys, repo, None)
    );
    sys.add_file(
        Path::new("/Users/test/.githooks/pre-commit"),
        b"#!/bin/sh\nheimr --repo \"$(git rev-parse --show-toplevel)\" check --staged\n",
    );
    assert_eq!(
        hook::describe(&sys, repo, None),
        "the pre-commit hook in the shared hooks folder ~/.githooks calls heimr"
    );
    let own = Some(PathBuf::from("/Users/test/own.json"));
    let told = hook::describe(&sys, repo, own);
    assert!(
        told.contains("calls heimr without the state file") && told.contains("own.json check"),
        "{told}"
    );
}
