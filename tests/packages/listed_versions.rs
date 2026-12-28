use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::commands::{self, ApplyOptions};
use heimr::fake::FakeSystem;
use heimr::prune::PruneOptions;
use heimr::system::System;
use std::path::Path;

const INFO_CALL: &str = "brew info --json=v2 --installed";
const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;
const CLEANUP: &str = "brew bundle cleanup --no-cargo --file /tmp/heimr-Brewfile";
const INSTALL: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
const NPM_LS: &str = "npm ls -g --json --depth=0";
const WIRE: &str = "example.com/wire/cmd/wire";

fn mac(lists: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    let text = format!("{ONLY_PACKAGES}[packages]\n{lists}");
    sys.add_file(Path::new("/repo/heimr.toml"), text.as_bytes());
    sys.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    sys.set_output(INFO_CALL, 0, EMPTY_INFO);
    sys.set_output(CLEANUP, 0, "");
    sys.set_output(INSTALL, 0, "");
    sys
}

fn wire_after(sys: &FakeSystem, call: Option<&str>) {
    let file = "/Users/test/go/bin/wire";
    let ask = format!("go version -m {file}");
    let built =
        format!("{file}: go1.27.4\n\tpath\t{WIRE}\n\tmod\texample.com/wire\tv0.6.0\th1:abc=\n");
    sys.set_output("go env GOBIN", 0, "\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.add_file(Path::new(file), b"binary");
    match call {
        Some(call) => {
            sys.set_output(&ask, 1, "");
            sys.set_output_after(call, &ask, 0, built);
        }
        None => sys.set_output(&ask, 0, built),
    }
}

fn apply(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap()
}

#[test]
fn prune_keeps_a_tool_the_repo_lists_with_a_version() {
    let sys = mac(&format!(
        "npm = [\"typescript@5.8\"]\nuv = [\"ruff==0.6.9\", \"Black@24\"]\ngo = [\"{WIRE}@v0.6.0\"]\nvscode = [\"golang.Go@0.50.0\"]\n"
    ));
    let listed =
        r#"{"dependencies":{"typescript":{"version":"5.8.3"},"prettier":{"version":"3.6.2"}}}"#;
    sys.set_output(NPM_LS, 0, listed);
    let uv = "black v24.2.0\n- black\nmypy v1.11.0\n- mypy\nruff v0.6.9\n- ruff\n";
    sys.set_output("uv tool list", 0, uv);
    sys.set_output(
        "uv tool list --show-with --show-extras --show-version-specifiers",
        0,
        "black v24.2.0 [extras: jupyter]\n- black\nmypy v1.11.0\n- mypy\nruff v0.6.9\n- ruff\n",
    );
    sys.set_output("code --list-extensions", 0, "golang.go\na.b\n");
    wire_after(&sys, None);
    let (ctx, _) = load(&sys);
    assert_eq!(commands::prune(&ctx, PruneOptions::default()).unwrap(), 0);
    let text = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    for line in [
        "npm \"typescript\"",
        "uv \"ruff\"",
        "uv \"black[jupyter]\"",
        &format!("go \"{WIRE}\""),
        "vscode \"golang.go\"",
    ] {
        assert!(text.lines().any(|l| l == line), "{line}\n{text}");
    }
    for name in ["prettier", "mypy", "a.b"] {
        assert!(!text.contains(name), "{name}\n{text}");
    }
}

const LISTED_AND_NOT: [(&str, &str, bool); 6] = [
    ("typescript", "npm/typescript@5.8", true),
    ("Ruff", "uv/ruff==0.6.9", true),
    ("vscode/golang.go", "vscode/golang.Go@0.50.0", true),
    ("wire", "go/example.com/wire/cmd/wire@v0.6.0", true),
    ("npm/typescript@5.8", "npm/typescript@5.8", true),
    ("prettier", "", false),
];

#[test]
fn named_prune_scenario() {
    if !child() {
        return;
    }
    let sys = mac(&format!(
        "npm = [\"typescript@5.8\"]\nuv = [\"ruff==0.6.9\"]\ngo = [\"{WIRE}@v0.6.0\"]\nvscode = [\"golang.Go@0.50.0\"]\n"
    ));
    let listed =
        r#"{"dependencies":{"typescript":{"version":"5.8.3"},"prettier":{"version":"3.6.2"}}}"#;
    sys.set_output(NPM_LS, 0, listed);
    sys.set_output("uv tool list", 0, "ruff v0.6.9\n- ruff\n");
    sys.set_output("code --list-extensions", 0, "golang.go\n");
    wire_after(&sys, None);
    let (ctx, _) = load(&sys);
    for (name, _, _) in LISTED_AND_NOT {
        let options = PruneOptions::default().yes(true);
        heimr::prune::named(&ctx, &[name.to_string()], options).unwrap();
        let calls = sys.calls();
        let gone = calls.iter().filter(|c| c.contains("uninstall")).count();
        println!("{name}: {gone} so far");
    }
    println!(
        "binary there: {}",
        sys.exists(Path::new("/Users/test/go/bin/wire"))
    );
}

#[test]
fn a_tool_listed_with_a_version_is_not_pruned_by_its_name() {
    let out = printed!("named_prune_scenario");
    for (name, entry, stays) in LISTED_AND_NOT {
        let count = usize::from(!stays);
        assert!(out.contains(&format!("{name}: {count} so far")), "{out}");
        assert!(
            !stays || out.contains(&format!("{entry} is in the repo")),
            "{out}"
        );
    }
    assert!(out.contains("binary there: true"), "{out}");
}

#[test]
fn prune_stops_when_a_tool_listed_with_a_version_cannot_be_read() {
    for (list, stops) in [("typescript@5.8", true), ("typescript", false)] {
        let sys = mac(&format!("npm = [\"{list}\"]\n"));
        sys.set_output(NPM_LS, 1, "");
        let (ctx, _) = load(&sys);
        let done = commands::prune(&ctx, PruneOptions::default());
        assert_eq!(done.is_err(), stops, "{done:?}");
    }
}

#[test]
fn apply_succeeds_once_a_tool_with_a_version_is_there() {
    let there = r#"{"dependencies":{"typescript":{"version":"5.8.3"}}}"#;
    for (after, code) in [(there, 0), ("{}", 1)] {
        let sys = mac("npm = [\"typescript@5.8\"]\n");
        sys.set_output(NPM_LS, 0, "{}");
        sys.set_output_after(INSTALL, NPM_LS, 0, after);
        assert_eq!(apply(&sys), code, "{after}");
        let text = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
        assert!(text.contains("npm \"typescript@5.8\""), "{text}");
    }
}

const SAID: [(&str, bool); 4] = [
    ("Installing jq\nInstalling jq has failed!\nInstalling typescript@5.8\n", true),
    ("Installing jq\nInstalling jq has failed!\nInstalling typescript@5.8\nInstalling typescript@5.8 has failed!\n", false),
    ("Installing jq\nInstalling jq has failed!\n", false),
    ("Installing jq\nInstalling typescript@5.8\n", false),
];

#[test]
fn another_failure_scenario() {
    if !child() {
        return;
    }
    let there = r#"{"dependencies":{"typescript":{"version":"5.8.3"}}}"#;
    for (at, (said, _)) in SAID.iter().enumerate() {
        let sys = mac("formulae = [\"jq\"]\nnpm = [\"typescript@5.8\"]\n");
        sys.set_output(NPM_LS, 0, there);
        sys.set_output(INSTALL, 1, *said);
        println!("run {at} exit {}", apply(&sys));
    }
}

#[test]
fn a_tool_with_a_version_is_not_blamed_for_the_failure_of_another_package() {
    let out = printed!("another_failure_scenario");
    let mut rest = out.as_str();
    for (at, (_, arrived)) in SAID.iter().enumerate() {
        let (run, after) = rest.split_once(&format!("run {at} exit 1")).unwrap();
        rest = after;
        assert_eq!(run.contains("Applied 1 of 2"), *arrived, "{at}: {run}");
        let both = run.contains("for formula/jq, npm/typescript@5.8;");
        assert_eq!(both, !arrived, "{at}: {run}");
    }
}

#[test]
fn go_itself_installs_a_go_tool_with_a_version() {
    let sys = mac(&format!(
        "formulae = [\"jq\"]\ngo = [\"{WIRE}@v0.6.0\", \"example.org/tidy\"]\n"
    ));
    let put = format!("go install -C / {WIRE}@v0.6.0");
    sys.set_output(&put, 0, "");
    wire_after(&sys, Some(&put));
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let filter = Some("wire@v0.6.0");
    let code = commands::apply(&ctx, &mut state, Some("packages"), filter, options).unwrap();
    assert_eq!((code, sys.called(&put)), (0, true), "{:?}", sys.calls());
    assert!(!sys.called("brew bundle install"), "{:?}", sys.calls());
    apply(&sys);
    let text = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert!(text.contains("go \"example.org/tidy\""), "{text}");
    assert!(!text.contains(WIRE), "{text}");
}

#[test]
fn without_go_scenario() {
    if !child() {
        return;
    }
    let there = r#"{"formulae":[{"name":"go@1.26","full_name":"go@1.26","installed":[{"version":"1.26.5","installed_on_request":true}]}],"casks":[]}"#;
    let none = r#"{"formulae":[],"casks":[]}"#;
    for (formulae, info) in [
        ("[]", there),
        ("[\"go@1.26\"]", none),
        ("[\"go@1.25\", \"go@1.26\"]", there),
    ] {
        let sys = mac(&format!(
            "formulae = {formulae}\ngo = [\"{WIRE}@v0.6.0\"]\n"
        ));
        sys.set_output(INFO_CALL, 0, info);
        sys.without_tool("go");
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().all(true).yes(true);
        let filter = Some("wire@v0.6.0");
        let code = commands::apply(&ctx, &mut state, Some("packages"), filter, options);
        println!("exit {}", code.unwrap());
        assert!(!sys.called("go install"), "{:?}", sys.calls());
    }
}

#[test]
fn a_go_tool_with_a_version_says_when_go_itself_is_missing() {
    let out = printed!("without_go_scenario");
    let runs: Vec<&str> = out.split("exit 1").collect();
    assert_eq!(runs.len(), 4, "{out}");
    let absent = "Go is not installed on this Mac";
    for (run, (what, way)) in runs.iter().zip([
        (absent, "add go --type formula"),
        (absent, "apply packages formula/go@1.26"),
        (
            "Homebrew has go@1.26 installed but not linked",
            "`brew link go@1.26`",
        ),
    ]) {
        assert!(run.contains(what), "{out}");
        assert!(run.contains(way), "{way}: {out}");
        assert!(!run.contains("os error"), "{out}");
    }
}

#[test]
fn go_from_the_list_arrives_before_the_tools_that_need_it() {
    let sys = mac(&format!("formulae = [\"go\"]\ngo = [\"{WIRE}@v0.6.0\"]\n"));
    let put = format!("go install -C / {WIRE}@v0.6.0");
    sys.set_output(&put, 0, "");
    wire_after(&sys, Some(&put));
    apply(&sys);
    let calls = sys.calls();
    let at = |call: &str| calls.iter().position(|c| c == call);
    assert!(at(INSTALL).is_some() && at(INSTALL) < at(&put), "{calls:?}");
}

#[test]
fn a_go_tool_with_a_version_that_does_not_build_is_a_failure() {
    let sys = mac(&format!("go = [\"{WIRE}@v9\"]\n"));
    wire_after(&sys, None);
    let put = format!("go install -C / {WIRE}@v9");
    sys.set_output(&put, 1, "go: no matching versions\n");
    assert_eq!(apply(&sys), 1);
    assert!(sys.called(&put));
}

#[test]
fn an_odd_go_version_never_reaches_a_command_line() {
    for name in [
        "x@v1",
        "example.com/x@-v1",
        "example.com/x@v1 -o",
        "example.com/x@",
    ] {
        let sys = mac(&format!("go = [\"{name}\"]\n"));
        wire_after(&sys, None);
        assert_eq!(apply(&sys), 1, "{name}");
        assert!(!sys.called("go install"), "{name} {:?}", sys.calls());
    }
}
