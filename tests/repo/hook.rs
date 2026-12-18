use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::hook::{self, HookState};
use std::path::{Path, PathBuf};

const HOOK: &str = "/repo/.git/hooks/pre-commit";

fn setup(config: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    sys.set_output("git -C /repo rev-parse --is-inside-work-tree", 0, "true\n");
    sys.set_output("git -C /repo rev-parse --git-path hooks", 0, ".git/hooks\n");
    sys
}

#[test]
fn installs_updates_and_removes_its_own_hook() {
    let sys = setup("[machine.TestMac]\n");
    let file = hook::install(&sys, Path::new("/repo"), "/Users/test/.cargo/bin/heimr").unwrap();
    assert_eq!(file, PathBuf::from(HOOK));
    let text = sys.file_text(Path::new(HOOK)).unwrap();
    assert!(text.starts_with("#!/bin/sh\n"), "{text}");
    assert!(text.contains("check --staged"), "{text}");
    assert!(
        text.contains("heimr=/Users/test/.cargo/bin/heimr"),
        "{text}"
    );
    assert_eq!(hook::state(&sys, Path::new(HOOK)).unwrap(), HookState::Ours);
    hook::install(&sys, Path::new("/repo"), "/opt/homebrew/bin/heimr").unwrap();
    assert!(sys
        .file_text(Path::new(HOOK))
        .unwrap()
        .contains("heimr=/opt/homebrew/bin/heimr"));
    assert_eq!(hook::uninstall(&sys, Path::new("/repo")).unwrap(), 0);
    assert!(sys.file(Path::new(HOOK)).is_none());
}

#[test]
fn a_binary_path_with_spaces_is_quoted() {
    let text = hook::script("/Users/some one/bin/heimr", "");
    assert!(text.contains("heimr='/Users/some one/bin/heimr'"), "{text}");
    assert!(text.contains("repo=\"$root\"\n"), "{text}");
    let nested = hook::script("/bin/heimr", "config/my mac/");
    assert!(
        nested.contains("repo=\"$root\"/'config/my mac'\n"),
        "{nested}"
    );
}

#[test]
fn a_hook_of_your_own_is_never_touched() {
    let sys = setup("[machine.TestMac]\n");
    sys.add_file(Path::new(HOOK), b"#!/bin/sh\nnpm test\n");
    let err = hook::install(&sys, Path::new("/repo"), "/bin/heimr").unwrap_err();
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
    assert!(hook::install(&sys, Path::new("/repo"), "/bin/heimr").is_ok());
    assert!(hook::describe(&sys, Path::new("/repo")).contains("calls heimr"));
}

#[test]
fn a_shared_hooks_folder_is_left_alone() {
    let sys = setup("[machine.TestMac]\n");
    sys.set_output(
        "git -C /repo config --get core.hooksPath",
        0,
        "/Users/test/.githooks\n",
    );
    let err = hook::install(&sys, Path::new("/repo"), "/bin/heimr").unwrap_err();
    assert!(format!("{err}").contains("core.hooksPath"), "{err}");
    assert!(!sys.calls().iter().any(|c| c.starts_with("write")));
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
fn a_hook_line_is_recognized_the_same_way_everywhere() {
    use heimr::hook::{calls_heimr, own_line};
    assert!(calls_heimr(&own_line("")));
    assert!(calls_heimr(&own_line("config/")));
    assert!(calls_heimr("  heimr check --staged || exit 1"));
    assert!(!calls_heimr("# heimr check --staged"));
    assert!(!calls_heimr("npm run check --staged"));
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
        hook::describe(&sys, repo).starts_with("not available"),
        "{}",
        hook::describe(&sys, repo)
    );
    sys.add_file(
        Path::new("/Users/test/.githooks/pre-commit"),
        b"#!/bin/sh\nheimr --repo \"$(git rev-parse --show-toplevel)\" check --staged\n",
    );
    assert_eq!(
        hook::describe(&sys, repo),
        "the pre-commit hook in the shared hooks folder ~/.githooks calls heimr"
    );
}
