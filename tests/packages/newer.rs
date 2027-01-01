use crate::support::{child, load, printed, ONLY_PACKAGES};
use heimr::areas::packages::PackageKind;
use heimr::commands::{self, UpgradeOptions};
use heimr::fake::FakeSystem;
use heimr::newer::{self, Newest, Package};
use heimr::runner::{go_reason, npm_reason, uv_reason};
use std::path::Path;

const NPM_LS: &str = "npm ls -g --json --depth=0";
const NPM_ASK: &str =
    "npm outdated -g --json --fetch-retries=0 --fetch-timeout=10000 --no-update-notifier";
const NPM_PUT: &str = "npm install -g --no-fund --no-audit --no-update-notifier typescript@5.9.3";
const GO_ASK: &str = "go list -C / -e -m -json example.com/wire@latest";
const GO_PUT: &str = "go install -C / example.com/wire/cmd/wire@v0.7.0";
const WIRE: &str = "go version -m /Users/test/go/bin/wire";
const UV_ASK: &str = "uv tool list --outdated";
const UV_PUT: &str = "uv tool upgrade ruff";
const CODE_LS: &str = "code --list-extensions --show-versions";
const CODE_ALL: &str = "code --update-extensions";
const EXTENSIONS: &str = "/Users/test/.vscode/extensions/extensions.json";
const EVERYTHING: &str = "npm = [\"typescript\", \"@angular/cli\"]\ngo = [\"example.com/wire/cmd/wire\"]\nuv = [\"ruff\"]\nvscode = [\"golang.go\", \"rust-lang.rust-analyzer\"]\n";

fn bare_mac(lists: &str) -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\n{lists}").as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.11\n");
    sys.set_output("brew update --quiet", 0, "");
    sys
}

fn npm_list(typescript: &str) -> String {
    serde_json::json!({ "name": "lib", "dependencies": {
        "npm": { "version": "11.20.0" },
        "typescript": { "version": typescript },
        "@angular/cli": { "version": "21.0.0" },
    }})
    .to_string()
}

fn npm_view(package: &str) -> String {
    format!("npm view {package} version --json --fetch-retries=0 --fetch-timeout=10000 --no-update-notifier")
}

fn with_npm(sys: &FakeSystem) {
    sys.set_output(NPM_LS, 0, npm_list("5.8.2"));
    for ask in [NPM_ASK.to_string(), format!("{NPM_ASK} typescript")] {
        sys.set_output(
            &ask,
            1,
            r#"{"npm":{"current":"11.20.0","latest":"12.0.0"},"typescript":{"current":"5.8.2","wanted":"5.9.3","latest":"5.9.3","dependent":"global"}}"#,
        );
    }
    sys.set_output(&format!("{NPM_ASK} @angular/cli"), 0, "{}");
    sys.set_output(&npm_view("typescript@5.8.2"), 0, "\"5.8.2\"\n");
    sys.set_output(&npm_view("@angular/cli@21.0.0"), 0, "\"21.0.0\"\n");
    sys.set_output(NPM_PUT, 0, "\nchanged 1 package in 2s\n");
    sys.set_output_after(NPM_PUT, NPM_LS, 0, npm_list("5.9.3"));
}

fn wire(version: &str, sum: &str) -> String {
    format!("/Users/test/go/bin/wire: go1.27.4\n\tpath\texample.com/wire/cmd/wire\n\tmod\texample.com/wire\t{version}\t{sum}\n\tdep\tgolang.org/x/mod\tv0.3.0\th1:abc=\n\tbuild\t-compiler=gc\n")
}

fn with_go(sys: &FakeSystem) {
    sys.set_output("go env GOBIN", 0, "\n");
    sys.set_output("go env GOPATH", 0, "/Users/test/go\n");
    sys.add_file(Path::new("/Users/test/go/bin/wire"), b"binary");
    sys.set_output(WIRE, 0, wire("v0.6.0", "h1:abc="));
    sys.set_output(
        GO_ASK,
        0,
        "{\n\t\"Path\": \"example.com/wire\",\n\t\"Version\": \"v0.7.0\",\n\t\"Query\": \"latest\"\n}\n",
    );
    sys.set_output(GO_PUT, 0, "go: downloading example.com/wire v0.7.0\n");
    sys.set_output_after(GO_PUT, WIRE, 0, wire("v0.7.0", "h1:def="));
}

fn with_uv(sys: &FakeSystem) {
    sys.set_output("uv tool list", 0, "ruff v0.6.9\n- ruff\n");
    sys.set_output("uv tool dir", 0, "/Users/test/.local/share/uv/tools\n");
    sys.set_output(UV_ASK, 0, "ruff v0.6.9 [latest: 0.7.0]\n- ruff\n");
    sys.set_output(UV_PUT, 0, "Updated ruff v0.6.9 -> v0.7.0\n");
    sys.set_output_after(UV_PUT, "uv tool list", 0, "ruff v0.7.0\n- ruff\n");
}

fn receipt(sys: &FakeSystem, requirement: &str) {
    sys.add_file(
        Path::new("/Users/test/.local/share/uv/tools/ruff/uv-receipt.toml"),
        format!("[tool]\nrequirements = [{{ name = \"ruff\"{requirement} }}]\n").as_bytes(),
    );
}

fn record(id: &str, version: &str, more: serde_json::Value) -> serde_json::Value {
    let mut metadata = serde_json::json!({
        "source": "gallery", "pinned": false, "preRelease": false, "isPreReleaseVersion": false
    });
    for (key, value) in more.as_object().unwrap() {
        metadata[key] = value.clone();
    }
    serde_json::json!({ "identifier": { "id": id }, "version": version, "metadata": metadata })
}

fn with_code(sys: &FakeSystem, go: serde_json::Value) {
    sys.set_output("code --version", 0, "1.147.0\n");
    sys.set_output("code --help", 0, "  --update-extensions  Update\n");
    sys.set_output(
        "code --list-extensions",
        0,
        "golang.go\nrust-lang.rust-analyzer\n",
    );
    sys.set_output(
        CODE_LS,
        0,
        "golang.go@0.50.0\nrust-lang.rust-analyzer@0.4.1\n",
    );
    let records = serde_json::json!([
        record("golang.go", "0.50.0", go),
        record("rust-lang.rust-analyzer", "0.4.1", serde_json::json!({})),
    ]);
    sys.add_file(Path::new(EXTENSIONS), records.to_string().as_bytes());
    let after = "golang.go@0.52.0\nrust-lang.rust-analyzer@0.4.1\n";
    for run in [
        CODE_ALL,
        "code --install-extension golang.go --force",
        "code --install-extension rust-lang.rust-analyzer --force",
    ] {
        sys.set_output(run, 0, "");
        sys.set_output_after(run, CODE_LS, 0, after);
    }
}

fn whole_mac() -> FakeSystem {
    let sys = bare_mac(EVERYTHING);
    with_npm(&sys);
    with_go(&sys);
    with_uv(&sys);
    with_code(&sys, serde_json::json!({}));
    sys
}

fn upgrade(sys: &FakeSystem, names: &[&str], except: &[&str]) -> commands::Upgraded {
    let (ctx, mut state) = load(sys);
    let own = |l: &[&str]| -> Vec<String> { l.iter().map(|n| n.to_string()).collect() };
    let options = UpgradeOptions::default().yes(true);
    commands::upgrade_report(&ctx, &mut state, &own(names), &own(except), options).unwrap()
}

fn changes(sys: &FakeSystem) -> Vec<String> {
    let mut calls = sys.calls();
    calls.retain(|c| {
        [
            "npm install",
            "go install",
            "uv tool upgrade",
            "code --install",
            "code --update",
        ]
        .iter()
        .any(|p| c.starts_with(p))
    });
    calls
}

#[test]
fn every_source_is_updated_to_the_version_the_plan_shows() {
    let sys = whole_mac();
    let done = upgrade(&sys, &[], &[]);
    assert_eq!(done.code, 0);
    assert_eq!(changes(&sys), [GO_PUT, NPM_PUT, UV_PUT, CODE_ALL]);
    assert_eq!(
        done.done,
        [
            "go/example.com/wire/cmd/wire",
            "npm/typescript",
            "uv/ruff",
            "vscode/golang.go"
        ]
    );
}

#[test]
fn everything_scenario() {
    if child() {
        upgrade(&whole_mac(), &[], &[]);
    }
}

#[test]
fn the_plan_and_the_result_say_what_is_known() {
    let out = printed!("everything_scenario");
    for line in [
        "npm typescript",
        "5.8.2",
        "VS Code does not report beforehand whether there is a newer version; heimr has it look and then shows what changed: golang.go, rust-lang.rust-analyzer",
        "typescript 5.9.3",
        "wire v0.7.0",
        "ruff 0.7.0",
        "golang.go 0.50.0 to 0.52.0",
        "Upgraded 4 packages; nothing newer for 1 more.",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(!out.contains("rust-analyzer 0.4.1"), "{out}");
    assert_eq!(out.matches("typescript 5.9.3").count(), 1, "{out}");
}

#[test]
fn outdated_scenario() {
    if !child() {
        return;
    }
    let sys = whole_mac();
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    println!("exit {code}");
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn the_list_of_newer_versions_counts_only_what_it_knows() {
    let out = printed!("outdated_scenario");
    assert!(
        out.contains("3 of 4 packages have a newer version."),
        "{out}"
    );
    assert!(out.contains("VS Code does not report beforehand"), "{out}");
    assert!(out.contains("exit 0"), "{out}");
}

#[test]
fn without_a_terminal_nothing_changes_and_the_flag_is_named() {
    let sys = whole_mac();
    let (ctx, mut state) = load(&sys);
    let options = UpgradeOptions::default();
    let code = commands::upgrade(&ctx, &mut state, None, options).unwrap();
    assert_eq!(code, 2);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn a_name_a_source_and_except_choose_the_packages() {
    let sys = whole_mac();
    assert_eq!(upgrade(&sys, &["typescript"], &[]).code, 0);
    assert_eq!(changes(&sys), [NPM_PUT]);
    assert!(!sys.called("uv tool list --outdated"), "{:?}", sys.calls());
    assert!(!sys.called("go list"), "{:?}", sys.calls());
    let sys = whole_mac();
    upgrade(&sys, &["uv", "go"], &[]);
    assert_eq!(changes(&sys), [GO_PUT, UV_PUT]);
    let sys = whole_mac();
    upgrade(&sys, &[], &["npm", "wire", "vscode"]);
    assert_eq!(changes(&sys), [UV_PUT]);
    let sys = whole_mac();
    upgrade(&sys, &["wire"], &[]);
    assert_eq!(changes(&sys), [GO_PUT]);
}

#[test]
fn an_unlisted_package_is_updated_and_an_ignored_one_is_not() {
    let sys = bare_mac("");
    with_npm(&sys);
    upgrade(&sys, &[], &[]);
    assert_eq!(changes(&sys), [NPM_PUT]);
    let sys = bare_mac("ignore = [\"typescript\"]\n");
    with_npm(&sys);
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn a_version_named_in_the_repo_holds_the_package() {
    for (list, load_tool) in [
        ("npm = [\"typescript@5.8\"]\n", with_npm as fn(&FakeSystem)),
        ("go = [\"example.com/wire/cmd/wire@v0.6.0\"]\n", with_go),
        ("uv = [\"ruff==0.6.9\"]\n", with_uv),
        ("uv = [\"Ruff<0.7\"]\n", with_uv),
        ("uv = [\"ruff@0.6.9\"]\n", with_uv),
    ] {
        let sys = bare_mac(list);
        load_tool(&sys);
        assert_eq!(upgrade(&sys, &[], &[]).code, 0, "{list}");
        assert_eq!(changes(&sys), Vec::<String>::new(), "{list}");
    }
    for (list, load_tool, put) in [
        (
            "npm = [\"typescript@latest\"]\n",
            with_npm as fn(&FakeSystem),
            NPM_PUT,
        ),
        ("npm = [\"typescript-go@1\"]\n", with_npm, NPM_PUT),
        (
            "go = [\"example.com/wire/cmd/wire@latest\"]\n",
            with_go,
            GO_PUT,
        ),
    ] {
        let sys = bare_mac(list);
        load_tool(&sys);
        upgrade(&sys, &[], &[]);
        assert_eq!(changes(&sys), [put], "{list}");
    }
}

#[test]
fn held_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("npm = [\"typescript@5.8\"]\n");
    with_npm(&sys);
    upgrade(&sys, &[], &[]);
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    receipt(&sys, ", specifier = \"==0.6.9\"");
    upgrade(&sys, &[], &[]);
}

#[test]
fn a_held_package_names_who_holds_it() {
    let out = printed!("held_scenario");
    assert!(out.contains("typescript pinned in the repo"), "{out}");
    assert!(out.contains("ruff pinned in uv"), "{out}");
    assert!(!out.contains("brew pin"), "{out}");
}

#[test]
fn uv_keeps_an_exact_pin_and_looks_within_a_range() {
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    receipt(&sys, ", specifier = \"==0.6.9\"");
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    receipt(&sys, ", specifier = \"<0.7\"");
    sys.set_output_after(UV_PUT, "uv tool list", 0, "ruff v0.6.10\n- ruff\n");
    let done = upgrade(&sys, &[], &[]);
    assert_eq!((done.code, done.done.len()), (0, 1));
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    receipt(&sys, ", git = \"https://example.com/ruff\"");
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn a_uv_without_the_outdated_flag_looks_for_itself() {
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    sys.set_output_full(
        UV_ASK,
        2,
        "",
        "error: unexpected argument '--outdated' found\n",
    );
    let done = upgrade(&sys, &[], &[]);
    assert_eq!((done.code, done.done.len()), (0, 1));
    assert_eq!(changes(&sys), [UV_PUT]);
}

fn two_npm_mac() -> FakeSystem {
    let sys = whole_mac();
    sys.set_output(
        NPM_ASK,
        1,
        r#"{"@angular/cli":{"current":"21.0.0","latest":"21.1.0"},"typescript":{"current":"5.8.2","latest":"5.9.3"}}"#,
    );
    sys.set_output_full(
        "npm install -g --no-fund --no-audit --no-update-notifier @angular/cli@21.1.0",
        243,
        "",
        "npm error code EACCES\nnpm error syscall mkdir\nnpm error Error: EACCES: permission denied, mkdir '/usr/local/lib'\n",
    );
    sys
}

#[test]
fn one_failing_package_does_not_stop_the_others() {
    let sys = two_npm_mac();
    let done = upgrade(&sys, &[], &[]);
    assert_eq!(done.code, 1);
    let ran = changes(&sys);
    assert!(ran.contains(&NPM_PUT.to_string()), "{ran:?}");
    assert!(ran.contains(&UV_PUT.to_string()), "{ran:?}");
    assert!(done.done.contains(&"npm/typescript".to_string()));
    assert!(!done.done.contains(&"npm/@angular/cli".to_string()));
}

#[test]
fn one_fails_scenario() {
    if child() {
        upgrade(&two_npm_mac(), &["npm"], &[]);
    }
}

#[test]
fn a_failed_package_shows_the_reason_npm_gave() {
    let out = printed!("one_fails_scenario");
    assert!(
        out.contains("npm: @angular/cli: Error: EACCES: permission denied, mkdir '/usr/local/lib'"),
        "{out}"
    );
    assert!(out.contains("still behind: @angular/cli"), "{out}");
    assert!(
        out.contains("heimr upgrade 'npm/@angular/cli'")
            || out.contains("heimr upgrade npm/@angular/cli"),
        "{out}"
    );
    assert!(out.contains("Upgraded 1 of 2; 1 still behind"), "{out}");
}

#[test]
fn a_tool_that_changed_nothing_never_shows_a_tick() {
    let out = printed!("unmoved_scenario");
    assert!(!out.contains("ruff 0.7.0"), "{out}");
    assert!(out.contains("still behind: ruff"), "{out}");
}

#[test]
fn unmoved_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("uv = [\"ruff\"]\n");
    with_uv(&sys);
    sys.set_output(UV_PUT, 0, "Nothing to upgrade\n");
    sys.set_output_after(UV_PUT, "uv tool list", 0, "ruff v0.6.9\n- ruff\n");
    let done = upgrade(&sys, &[], &[]);
    assert_eq!((done.code, done.done.len()), (1, 0));
}

#[test]
fn offline_scenario() {
    if !child() {
        return;
    }
    let sys = whole_mac();
    for name in ["", " typescript", " @angular/cli"] {
        sys.set_output(
            &format!("{NPM_ASK}{name}"),
            1,
            r#"{"error":{"code":"ENOTFOUND","summary":"request to https://registry.npmjs.org failed","detail":"x"}}"#,
        );
    }
    sys.hang(UV_ASK);
    sys.set_output(
        GO_ASK,
        0,
        r#"{"Path":"example.com/wire","Version":"latest","Error":{"Err":"dial tcp: lookup proxy.golang.org: no such host"}}"#,
    );
    let (ctx, mut state) = load(&sys);
    let code = commands::outdated(&ctx, &mut state, None, None, false).unwrap();
    println!("exit {code}");
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    println!("unchecked {}", survey.unchecked.join(","));
}

#[test]
fn a_registry_that_does_not_answer_leaves_its_packages_out() {
    let out = printed!("offline_scenario");
    for line in [
        "npm did not answer, so these are left out: ",
        "request to https://registry.npmjs.org failed",
        "uv did not answer, so these are left out: ruff",
        "go did not answer, so these are left out: wire (dial tcp",
        "exit 1",
        "unchecked go example.com/wire/cmd/wire,npm @angular/cli,npm typescript,uv ruff",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(!out.contains("up to date"), "{out}");
}

#[test]
fn a_go_program_built_here_or_renamed_stays() {
    for (file, version, sum) in [
        ("wire", "(devel)", ""),
        ("wire", "v0.6.0", ""),
        ("mywire", "v0.6.0", "h1:abc="),
    ] {
        let sys = bare_mac("");
        with_go(&sys);
        let text = wire(version, sum);
        let p = newer::parse_go_package(file, &text).unwrap();
        assert!(p.keeps.is_some(), "{file} {version}");
        if file == "wire" {
            sys.set_output(WIRE, 0, text);
            assert_eq!(upgrade(&sys, &[], &[]).code, 0);
            assert!(!sys.called("go list"), "{:?}", sys.calls());
            assert_eq!(changes(&sys), Vec::<String>::new());
        }
    }
}

#[test]
fn build_tags_and_major_versions_of_go_programs_are_kept() {
    let sys = bare_mac("");
    with_go(&sys);
    let text = "x: go1.27.4\n\tpath\texample.com/tool/v2\n\tmod\texample.com/tool/v2\tv2.0.0\th1:a=\n\tbuild\t-tags=extended,netgo\n";
    let p = newer::parse_go_package("tool", text).unwrap();
    assert_eq!((p.keeps, p.tags.as_str()), (None, "extended,netgo"));
    let odd = text.replace("extended,netgo", "a;b");
    assert!(newer::parse_go_package("tool", &odd)
        .unwrap()
        .keeps
        .is_some());
    sys.set_output(
        WIRE,
        0,
        format!("{}\tbuild\t-tags=netgo\n", wire("v0.6.0", "h1:abc=")),
    );
    let put = "go install -C / -tags=netgo example.com/wire/cmd/wire@v0.7.0";
    sys.set_output(put, 0, "");
    sys.set_output_after(put, WIRE, 0, wire("v0.7.0", "h1:def="));
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), [put]);
}

#[test]
fn a_go_module_that_is_gone_is_no_failure() {
    let sys = bare_mac("");
    with_go(&sys);
    sys.set_output(
        GO_ASK,
        0,
        r#"{"Path":"example.com/wire","Version":"latest","Error":{"Err":"reading https://proxy.golang.org/x: 404 Not Found"}}"#,
    );
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn go_ignores_a_workspace_of_the_current_folder() {
    let sys = bare_mac("");
    with_go(&sys);
    upgrade(&sys, &[], &[]);
    for call in [GO_ASK, GO_PUT] {
        let env = sys.environment_of(call).unwrap();
        assert!(env.contains(&("GOWORK".into(), "off".into())), "{env:?}");
        assert!(env.contains(&("GIT_TERMINAL_PROMPT".into(), "0".into())));
    }
}

#[test]
fn an_npm_package_from_a_folder_stays() {
    let sys = bare_mac("");
    with_npm(&sys);
    let linked =
        r#"{"dependencies":{"typescript":{"version":"5.8.2","resolved":"file:../../ts"}}}"#;
    sys.set_output(NPM_LS, 0, linked);
    assert_eq!(upgrade(&sys, &["typescript"], &[]).code, 0);
    assert!(!sys.called("npm outdated"), "{:?}", sys.calls());
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn an_extension_from_a_file_or_pinned_in_the_editor_stays_alone() {
    let other = "code --install-extension rust-lang.rust-analyzer --force";
    for about in [
        serde_json::json!({ "source": "vsix" }),
        serde_json::json!({ "pinned": true }),
        serde_json::json!({ "preRelease": true, "pinned": true }),
    ] {
        let sys = bare_mac("");
        with_code(&sys, about.clone());
        assert_eq!(upgrade(&sys, &[], &[]).code, 0);
        assert_eq!(changes(&sys), [other], "{about}");
    }
    let sys = bare_mac("vscode = [\"golang.go@0.50.0\"]\n");
    with_code(&sys, serde_json::json!({}));
    upgrade(&sys, &[], &[]);
    assert_eq!(changes(&sys), [other]);
}

#[test]
fn an_extension_that_follows_previews_is_only_updated_with_all_others() {
    let preview = serde_json::json!({ "preRelease": true });
    let sys = bare_mac("");
    with_code(&sys, preview.clone());
    upgrade(&sys, &[], &[]);
    assert_eq!(changes(&sys), [CODE_ALL]);
    let sys = bare_mac("");
    with_code(&sys, preview.clone());
    upgrade(&sys, &["golang.go"], &[]);
    assert_eq!(changes(&sys), Vec::<String>::new());
    let sys = bare_mac("");
    with_code(&sys, preview);
    sys.set_output("code --help", 0, "  --install-extension\n");
    upgrade(&sys, &[], &[]);
    assert_eq!(
        changes(&sys),
        ["code --install-extension rust-lang.rust-analyzer --force"]
    );
    let sys = bare_mac("");
    with_code(&sys, serde_json::json!({}));
    sys.set_unreadable(Path::new(EXTENSIONS));
    upgrade(&sys, &["golang.go"], &[]);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn an_extension_the_editor_could_not_update_fails_the_run() {
    let sys = bare_mac("");
    with_code(&sys, serde_json::json!({}));
    sys.set_output_full(
        CODE_ALL,
        0,
        "",
        "Error while updating extension rust-lang.rust-analyzer: getaddrinfo ENOTFOUND\n",
    );
    let done = upgrade(&sys, &[], &[]);
    assert_eq!(done.code, 1);
    assert_eq!(done.done, ["vscode/golang.go"]);
}

#[test]
fn nothing_newer_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    with_code(&sys, serde_json::json!({}));
    sys.set_output_after(
        CODE_ALL,
        CODE_LS,
        0,
        "golang.go@0.50.0\nrust-lang.rust-analyzer@0.4.1\n",
    );
    let done = upgrade(&sys, &[], &[]);
    println!("exit {} done {}", done.code, done.done.len());
}

#[test]
fn extensions_that_stayed_the_same_are_not_called_upgraded() {
    let out = printed!("nothing_newer_scenario");
    assert!(
        out.contains("Nothing to upgrade on TestMac; nothing newer for 2 packages."),
        "{out}"
    );
    assert!(out.contains("exit 0 done 0"), "{out}");
}

#[test]
fn a_name_that_could_be_an_option_never_reaches_a_command() {
    for (kind, name, fits) in [
        (PackageKind::Npm, "--prefix=/x", false),
        (PackageKind::Npm, "@/x", false),
        (PackageKind::Npm, "@-x/y", false),
        (PackageKind::Npm, "a b", false),
        (PackageKind::Npm, "@angular/cli", true),
        (PackageKind::Go, "-exec=x/y", false),
        (PackageKind::Go, "example.com/../x", false),
        (PackageKind::Go, "example.com/x\u{7}", false),
        (PackageKind::Go, "example.com/Wire/cmd", true),
        (PackageKind::Uv, "-x", false),
        (PackageKind::Uv, "ruff", true),
        (PackageKind::Vscode, "--force", false),
        (PackageKind::Vscode, "golang.go", true),
        (PackageKind::Cargo, "trunk", false),
    ] {
        assert_eq!(newer::usable(kind, name), fits, "{name}");
    }
    let sys = bare_mac("npm = [\"--registry=https://evil.example\"]\n");
    let listed = serde_json::json!({ "dependencies": {
        "--registry=https://evil.example": { "version": "1.0.0" }
    }});
    sys.set_output(NPM_LS, 0, listed.to_string());
    sys.set_output(
        NPM_ASK,
        1,
        r#"{"--registry=https://evil.example":{"latest":"2.0.0"}}"#,
    );
    upgrade(&sys, &[], &[]);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn a_registry_version_that_is_no_number_is_not_used() {
    for latest in ["file:/tmp/x", "9.9.9-../../x", "9.9.9 --prefix"] {
        let sys = bare_mac("");
        with_npm(&sys);
        let told = serde_json::json!({ "typescript": { "latest": latest } });
        sys.set_output(NPM_ASK, 1, told.to_string());
        upgrade(&sys, &[], &[]);
        assert_eq!(changes(&sys), Vec::<String>::new(), "{latest}");
    }
}

#[test]
fn a_preview_ahead_of_the_newest_release_is_not_taken_back() {
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(NPM_LS, 0, npm_list("6.0.0-beta.1"));
    let view = npm_view("typescript@6.0.0-beta.1");
    sys.set_output(&view, 0, "\"6.0.0-beta.1\"\n");
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn versions_follow_the_order_of_semver() {
    for (a, b, older) in [
        ("5.8.2", "5.9.3", true),
        ("5.10.0", "5.9.3", false),
        ("6.0.0-beta.2", "5.9.3", false),
        ("6.0.0-beta.2", "6.0.0-beta.10", true),
        ("6.0.0-rc.1", "6.0.0", true),
        ("6.0.0", "6.0.0-rc.1", false),
        (
            "v0.0.0-20240101000000-abcdef",
            "v0.0.0-20250101000000-012345",
            true,
        ),
        ("v2.0.0+incompatible", "v2.0.0+incompatible", false),
        ("latest", "1.0.0", false),
    ] {
        assert_eq!(newer::semver_older(a, b), older, "{a} {b}");
    }
}

#[test]
fn the_answers_of_the_tools_are_read() {
    let array = r#"{"a":[{"latest":"2.0.0"},{"latest":"2.0.0"}],"b":{"wanted":"1"}}"#;
    let found = newer::parse_npm_outdated(array.as_bytes()).unwrap();
    assert_eq!(found["a"].latest, "2.0.0");
    assert_eq!(found.len(), 1);
    assert!(newer::parse_npm_outdated(b"").unwrap().is_empty());
    assert!(newer::parse_npm_outdated(b"<html>").is_err());
    let modules = r#"{"Path":"a.b/c","Version":"v1.0.0"} {"Path":"a.b/d","Error":{"Err":"410 Gone"}} {"Path":"#;
    let found = newer::parse_go_modules(modules.as_bytes());
    assert_eq!(found["a.b/c"], Newest::Version("v1.0.0".into()));
    assert_eq!(found["a.b/d"], Newest::Missing);
    let mut p = Package {
        name: "ruff".into(),
        ..Default::default()
    };
    newer::read_uv_receipt("not toml [", &mut p);
    assert_eq!(p.limits, "");
    newer::read_uv_receipt(
        "[tool]\nrequirements = [{ name = \"ruff\" }]\nconstraints = [{ name = \"ruff\", specifier = \"== 0.6.9\" }]\n",
        &mut p,
    );
    assert!(p.exact());
}

#[test]
fn a_failure_is_told_in_the_words_of_the_tool() {
    let lines = |text: &str| -> Vec<String> { text.lines().map(String::from).collect() };
    let npm = "npm warn deprecated x@1\nnpm error code E404\nnpm error 404 Not Found - GET https://r/x\nnpm error A complete log of this run\n";
    assert_eq!(
        npm_reason(&lines(npm)).unwrap(),
        "E404, 404 Not Found - GET https://r/x"
    );
    let uv = "Resolved\nerror: Failed to upgrade ruff\n  Caused by: No solution\n  Caused by: no such host\n";
    assert_eq!(
        uv_reason(&lines(uv)).unwrap(),
        "Failed to upgrade ruff: no such host"
    );
    let go = "go: downloading a.b/c v1.0.0\n# a.b/c\nmain.go:3: undefined: x\n";
    assert_eq!(go_reason(&lines(go)).unwrap(), "main.go:3: undefined: x");
}

#[test]
fn the_sources_are_asked_at_the_same_time() {
    let sys = whole_mac();
    for call in [NPM_ASK, GO_ASK, UV_ASK] {
        sys.set_slow(call, 1500);
    }
    let (ctx, mut state) = load(&sys);
    let start = std::time::Instant::now();
    commands::version_survey(&ctx, &mut state).unwrap();
    let took = start.elapsed().as_millis();
    assert!((1500..4000).contains(&took), "{took}");
}

#[test]
fn a_plain_status_asks_no_registry() {
    let sys = whole_mac();
    let (ctx, mut state) = load(&sys);
    let options = commands::StatusOptions::default();
    commands::status(&ctx, &mut state, None, None, options).unwrap();
    for call in [NPM_ASK, GO_ASK, UV_ASK, CODE_LS] {
        assert!(!sys.called(call), "{call}");
    }
}

#[test]
fn a_tool_that_disappears_leaves_the_others_working() {
    let sys = whole_mac();
    let (ctx, mut state) = load(&sys);
    sys.set_output(NPM_PUT, 127, "env: node: No such file or directory\n");
    let options = UpgradeOptions::default().yes(true);
    let done = commands::upgrade_report(&ctx, &mut state, &[], &[], options).unwrap();
    assert_eq!(done.code, 1);
    assert_eq!(done.done.len(), 3, "{:?}", done.done);
}

#[test]
fn a_package_lost_in_a_failed_upgrade_can_be_installed_again() {
    let out = printed!("lost_scenario");
    assert!(out.contains("no longer installed: typescript"), "{out}");
    assert!(out.contains("npm install -g typescript"), "{out}");
    assert!(!out.contains("brew install"), "{out}");
}

#[test]
fn lost_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(NPM_PUT, 1, "npm error code EIO\n");
    sys.set_output_after(NPM_PUT, NPM_LS, 0, r#"{"dependencies":{}}"#);
    assert_eq!(upgrade(&sys, &[], &[]).code, 1);
}

#[test]
fn cursor_is_asked_through_its_own_command_and_named_so() {
    let out = printed!("cursor_scenario");
    assert!(out.contains("Cursor does not report beforehand"), "{out}");
    assert!(out.contains("golang.go 0.50.0 to 0.52.0"), "{out}");
}

#[test]
fn cursor_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    sys.without_tool("code");
    sys.without_tool("codium");
    sys.set_output("cursor --version", 0, "1.0.0\n");
    sys.set_output("cursor --help", 0, "--update-extensions\n");
    sys.set_output("cursor --list-extensions", 0, "golang.go\n");
    let list = "cursor --list-extensions --show-versions";
    sys.set_output(list, 0, "golang.go@0.50.0\n");
    let put = "cursor --update-extensions";
    sys.set_output(put, 0, "");
    sys.set_output_after(put, list, 0, "golang.go@0.52.0\n");
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
}

#[test]
fn a_survey_names_the_source_of_a_package() {
    let sys = whole_mac();
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    assert_eq!(
        survey.behind,
        ["go example.com/wire/cmd/wire", "npm typescript", "uv ruff"]
    );
    let at = |name: &str| survey.installed.get(name).cloned();
    assert_eq!(at("vscode golang.go").as_deref(), Some("0.50.0"));
    assert!(survey.unchecked.is_empty(), "{:?}", survey.unchecked);
}

fn mac_with_tools_of_the_same_name(direct: bool) -> FakeSystem {
    let sys = whole_mac();
    let formula = |name: &str, aliases: &[&str]| {
        serde_json::json!({
            "name": name, "full_name": name, "tap": "homebrew/core", "aliases": aliases,
            "versions": { "stable": "2.0" }, "outdated": true, "pinned": false,
            "installed": [{ "version": "1.0", "installed_on_request": direct, "installed_as_dependency": !direct }],
        })
    };
    let all = [
        formula("go", &[]),
        formula("uv", &[]),
        formula("node", &["npm"]),
    ];
    let info = serde_json::json!({ "formulae": all, "casks": [] });
    sys.set_output("brew info --json=v2 --installed", 0, info.to_string());
    sys.set_output("brew upgrade", 0, "");
    sys
}

#[test]
fn a_bare_source_name_means_everything_from_there() {
    for direct in [true, false] {
        for (name, put, tool) in [
            ("go", GO_PUT, Some("go")),
            ("uv", UV_PUT, Some("uv")),
            ("npm", NPM_PUT, None),
            ("vscode", CODE_ALL, None),
        ] {
            let sys = mac_with_tools_of_the_same_name(direct);
            upgrade(&sys, &[name], &[]);
            let brew: Vec<String> = sys
                .calls()
                .into_iter()
                .filter(|c| c.starts_with("brew upgrade -"))
                .collect();
            let wanted: Vec<String> = tool
                .map(|t| format!("brew upgrade --formula {t}"))
                .into_iter()
                .collect();
            assert_eq!(brew, wanted, "{name} {direct}");
            for other in [GO_PUT, UV_PUT, NPM_PUT, CODE_ALL] {
                assert_eq!(sys.called(other), other == put, "{name} {direct}: {other}");
            }
            let sys = mac_with_tools_of_the_same_name(direct);
            upgrade(&sys, &[], &[name]);
            assert!(!sys.called(put), "{name} {direct}");
            let brew = sys.calls().join("\n");
            let node = brew.contains("brew upgrade --formula") && brew.contains("node");
            assert!(node, "{name} {direct}: {brew}");
            if let Some(tool) = tool {
                let spared = !brew.lines().any(|c| {
                    c.starts_with("brew upgrade --formula") && c.split(' ').any(|w| w == tool)
                });
                assert!(spared, "{name} {direct}: {brew}");
            }
        }
        let sys = mac_with_tools_of_the_same_name(direct);
        upgrade(&sys, &["formula/go"], &[]);
        assert!(sys.called("brew upgrade --formula go") && !sys.called(GO_PUT));
    }
}

fn outdated_formula(sys: &FakeSystem, name: &str) -> String {
    const INFO: &str = "brew info --json=v2 --installed";
    let up = format!("brew upgrade --formula {name}");
    let info = |version: &str, outdated: bool| {
        let formula = serde_json::json!({
            "name": name, "full_name": name, "tap": "homebrew/core", "versions": { "stable": "2.0" },
            "outdated": outdated, "pinned": false, "linked_keg": version,
            "installed": [{ "version": version, "installed_on_request": true }],
        });
        serde_json::json!({ "formulae": [formula], "casks": [] }).to_string()
    };
    sys.set_output(INFO, 0, info("1.0", true));
    sys.set_output(&up, 0, "");
    sys.set_output_after(&up, INFO, 0, info("2.0", false));
    up
}

fn go_broken_until_upgraded(after: &str) -> FakeSystem {
    let sys = bare_mac("");
    with_go(&sys);
    let up = outdated_formula(&sys, "go");
    for (call, said) in [
        ("go env GOBIN", "\n"),
        ("go env GOPATH", "/Users/test/go\n"),
    ] {
        sys.set_output_full(call, 134, "", DYLD);
        if after != "broken" {
            sys.set_output_after(&up, call, 0, said);
        }
    }
    let offer = format!(r#"{{"Path":"example.com/wire","Version":"{after}"}}"#);
    sys.set_output(GO_ASK, 0, offer);
    sys
}

#[test]
fn a_source_the_upgrade_repaired_counts_as_checked() {
    for (after, code) in [("v0.6.0", 0), ("v0.7.0", 1), ("broken", 1)] {
        for names in [&["go"][..], &[]] {
            let sys = go_broken_until_upgraded(after);
            let done = upgrade(&sys, names, &[]);
            assert!(done.done.contains(&"formula/go".to_string()), "{after}");
            assert_eq!(done.code, code, "{after} {names:?}");
        }
    }
}

#[test]
fn npm_repaired_scenario() {
    if !child() {
        return;
    }
    let runs: [(&[&str], &[&str]); 3] = [
        (&[], &[]),
        (&["node", "typescript"], &[]),
        (&[], &["typescript"]),
    ];
    for (names, except) in runs {
        let sys = bare_mac("npm = [\"typescript\"]\n");
        with_npm(&sys);
        let up = outdated_formula(&sys, "node");
        sys.set_output_full(NPM_LS, 134, "", DYLD);
        sys.set_output_after(&up, NPM_LS, 0, npm_list("5.8.2"));
        sys.set_output(&npm_view("typescript@5.8.2"), 1, NOT_THERE);
        println!("exit {}", upgrade(&sys, names, except).code);
    }
}

#[test]
fn what_heimr_leaves_alone_behind_a_repaired_npm_is_named_in_the_same_run() {
    let out = printed!("npm_repaired_scenario");
    let left = "left unchanged: typescript; 5.9.3 is out, but npm finds no version 5.8.2 of it";
    let runs: Vec<&str> = out.split("exit 0").collect();
    assert_eq!(runs.len(), 4, "{out}");
    for (run, named) in runs.iter().zip([1, 1, 0]) {
        assert_eq!(run.matches(left).count(), named, "{out}");
    }
}

type Held<'a> = (&'a str, &'a dyn Fn(&FakeSystem), &'a str, bool);

#[test]
fn a_source_that_is_silent_is_not_needed_for_a_held_package() {
    let error = r#"{"error":{"code":"ENOTFOUND","summary":"no such host","detail":"x"}}"#;
    let gone = r#"{"Path":"example.com/wire","Version":"latest","Error":{"Err":"no such host"}}"#;
    let npm = |sys: &FakeSystem| {
        with_npm(sys);
        sys.set_output(NPM_ASK, 1, error);
        sys.set_output(&format!("{NPM_ASK} typescript"), 1, error);
    };
    let go = |sys: &FakeSystem| {
        with_go(sys);
        sys.set_output(GO_ASK, 0, gone);
    };
    let uv = |sys: &FakeSystem| {
        with_uv(sys);
        sys.hang(UV_ASK);
    };
    let uv_exact = |sys: &FakeSystem| {
        uv(sys);
        receipt(sys, ", specifier = \"==0.6.9\"");
    };
    let cases: [Held; 6] = [
        (
            "npm = [\"typescript@5.8\"]\nignore = [\"@angular/cli\"]\n",
            &npm,
            "typescript",
            true,
        ),
        (
            "go = [\"example.com/wire/cmd/wire@v0.6.0\"]\n",
            &go,
            "wire",
            true,
        ),
        ("uv = [\"ruff==0.6.9\"]\n", &uv, "ruff", true),
        ("uv = [\"ruff\"]\n", &uv_exact, "ruff", true),
        ("uv = [\"ruff\"]\n", &uv, "ruff", false),
        ("go = [\"example.com/wire/cmd/wire\"]\n", &go, "wire", false),
    ];
    for (list, load_tool, name, held) in cases {
        let sys = bare_mac(list);
        load_tool(&sys);
        let (ctx, mut state) = load(&sys);
        let survey = commands::version_survey(&ctx, &mut state).unwrap();
        assert_eq!(
            survey.unchecked.is_empty(),
            held,
            "{list}: {:?}",
            survey.unchecked
        );
        assert_eq!(upgrade(&sys, &[], &[]).code, i32::from(!held), "{list}");
        assert_eq!(upgrade(&sys, &[name], &[]).code, i32::from(!held), "{list}");
        assert_eq!(changes(&sys), Vec::<String>::new(), "{list}");
    }
}

fn two_go_programs(first: &str, second: &str) {
    let sys = bare_mac("");
    with_go(&sys);
    sys.add_file(Path::new("/Users/test/go/bin/tidy"), b"binary");
    let tidy = "/Users/test/go/bin/tidy: go1.27.4\n\tpath\texample.org/tidy\n\tmod\texample.org/tidy\tv1.0.0\th1:abc=\n";
    sys.set_output("go version -m /Users/test/go/bin/tidy", 0, tidy);
    let both = "go version -m /Users/test/go/bin/tidy /Users/test/go/bin/wire";
    let text = format!("{tidy}{}", wire("v0.6.0", "h1:abc="));
    sys.set_output(both, 0, text);
    let said = [("example.com/wire", first), ("example.org/tidy", second)].map(|(path, why)| {
        serde_json::json!({ "Path": path, "Version": "latest", "Error": { "Err": why } })
            .to_string()
    });
    sys.set_output(GO_ASK, 0, said[0].as_str());
    let ask = "go list -C / -e -m -json example.org/tidy@latest";
    sys.set_output(ask, 0, said[1].as_str());
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    println!("unchecked {}", survey.unchecked.len());
}

#[test]
fn two_reasons_scenario() {
    if !child() {
        return;
    }
    let lost = |m: &str| {
        format!("module {m}: Get \"https://proxy.golang.org/{m}/@v/list\": dial tcp: lookup proxy.golang.org: no such host")
    };
    two_go_programs(&lost("example.com/wire"), "unrecognized import path");
    two_go_programs(&lost("example.com/wire"), &lost("example.org/tidy"));
}

#[test]
fn every_silent_go_module_is_named_with_its_own_reason() {
    let out = printed!("two_reasons_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = |names: &str, why: &str| {
        format!("go did not answer, so these are left out: {names} ({why})")
    };
    let lost = "dial tcp: lookup proxy.golang.org: no such host";
    assert!(flat.contains(&named("wire", lost)), "{out}");
    assert!(
        flat.contains(&named("tidy", "unrecognized import path")),
        "{out}"
    );
    assert!(flat.contains(&named("wire, tidy", lost)), "{out}");
    assert_eq!(flat.matches("did not answer").count(), 3, "{out}");
    assert_eq!(flat.matches("unchecked 2").count(), 2, "{out}");
}

const LOGIN: &str = r#"{"error":{"code":"E401","summary":"Incorrect or missing password."}}"#;
const NOT_THERE: &str = r#"{"error":{"code":"E404","summary":"No match found for version"}}"#;

fn outdated_code(sys: &FakeSystem, filter: Option<&str>) -> i32 {
    let (ctx, mut state) = load(sys);
    commands::outdated(&ctx, &mut state, None, filter, false).unwrap()
}

#[test]
fn an_npm_package_the_registry_does_not_have_is_never_replaced() {
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(&npm_view("typescript@5.8.2"), 1, NOT_THERE);
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(upgrade(&sys, &["typescript"], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(&npm_view("typescript@5.8.2"), 0, "");
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
    assert_eq!(changes(&sys), Vec::<String>::new());
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(&npm_view("typescript@5.8.2"), 1, LOGIN);
    assert_eq!(upgrade(&sys, &[], &[]).code, 1);
    assert_eq!(changes(&sys), Vec::<String>::new());
}

#[test]
fn an_npm_package_under_another_name_is_never_replaced() {
    for (name, kept) in [("typescript-fork", true), ("typescript", false)] {
        let sys = bare_mac("");
        with_npm(&sys);
        let place = "/opt/homebrew/lib/node_modules/typescript";
        let said = serde_json::json!({ "typescript": { "latest": "5.9.3", "location": place } });
        sys.set_output(NPM_ASK, 1, said.to_string());
        let about = serde_json::json!({ "name": name, "version": "5.8.2" }).to_string();
        sys.add_file(&Path::new(place).join("package.json"), about.as_bytes());
        assert_eq!(upgrade(&sys, &[], &[]).code, 0, "{name}");
        assert_eq!(changes(&sys).is_empty(), kept, "{name}");
    }
}

#[test]
fn hidden_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    with_npm(&sys);
    let only = r#"{"dependencies":{"@angular/cli":{"version":"21.0.0"}}}"#;
    sys.set_output(NPM_LS, 0, only);
    sys.set_output(NPM_ASK, 0, "{}");
    sys.set_output(&npm_view("@angular/cli@21.0.0"), 1, NOT_THERE);
    println!("exit {}", outdated_code(&sys, None));
    println!("general exit {}", upgrade(&sys, &[], &[]).code);
    println!("end of the general run");
    let ask = format!("{NPM_ASK} @angular/cli");
    sys.set_output(&ask, 0, "{}");
    upgrade(&sys, &["npm/@angular/cli"], &[]);
}

#[test]
fn a_package_npm_leaves_out_of_its_answer_is_not_called_current() {
    let out = printed!("hidden_scenario");
    assert!(!out.contains("up to date"), "{out}");
    assert!(
        out.contains(
            "heimr upgrade leaves @angular/cli unchanged: npm finds no version 21.0.0 of it"
        ),
        "{out}"
    );
    let left = "left unchanged: @angular/cli; npm finds no version 21.0.0 of it";
    assert_eq!(out.matches(left).count(), 2, "{out}");
    let (general, named) = out.split_once("end of the general run").unwrap();
    assert!(general.contains("general exit 0"), "{out}");
    assert!(!named.contains(left), "{out}");
}

#[test]
fn withdrawn_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(&npm_view("typescript@5.8.2"), 1, NOT_THERE);
    outdated_code(&sys, None);
    upgrade(&sys, &[], &[]);
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    println!("survey: {}", survey.kept.join(" "));
    upgrade(&sys, &[], &["typescript"]);
}

#[test]
fn an_update_heimr_holds_back_is_named_with_its_version() {
    let out = printed!("withdrawn_scenario");
    let left = "left unchanged: typescript; 5.9.3 is out, but npm finds no version 5.8.2 of it";
    assert_eq!(out.matches(left).count(), 2, "{out}");
    assert!(out.contains("npm install -g typescript@5.9.3"), "{out}");
    assert!(out.contains("Every other package is up to date"), "{out}");
    let there = "survey: npm typescript; 5.9.3 is out, but npm finds no version 5.8.2";
    assert!(out.contains(there), "{out}");
}

#[test]
fn local_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    let linked = r#"{"dependencies":{"mine":{"resolved":"file:../mine"},"ours":{"resolved":"file:../ours"}}}"#;
    sys.set_output(NPM_LS, 0, linked);
    outdated_code(&sys, None);
    let (ctx, mut state) = load(&sys);
    let survey = commands::version_survey(&ctx, &mut state).unwrap();
    println!("survey: {}", survey.kept.len());
}

#[test]
fn packages_from_a_folder_are_named_here_and_not_to_other_macs() {
    let out = printed!("local_scenario");
    let left = "left unchanged: mine, ours (for each: npm installed it from a folder";
    assert!(out.contains(left), "{out}");
    assert!(out.contains("has nothing to update"), "{out}");
    assert!(out.contains("survey: 0"), "{out}");
}

const DYLD: &str = "dyld: Library not loaded: libicui18n.77.dylib\n";

fn broken_mac(lists: &str) -> FakeSystem {
    let sys = whole_mac();
    let text = format!("{ONLY_PACKAGES}[packages]\n{lists}");
    sys.add_file(Path::new("/repo/heimr.toml"), text.as_bytes());
    for call in [
        NPM_LS,
        "uv tool list",
        "go env GOBIN",
        "go env GOPATH",
        "code --list-extensions",
        CODE_LS,
    ] {
        sys.set_output_full(call, 134, "", DYLD);
    }
    sys
}

#[test]
fn a_broken_tool_is_no_tool_without_newer_versions() {
    for lists in [EVERYTHING, ""] {
        let sys = broken_mac(lists);
        assert_eq!(outdated_code(&sys, None), 1, "{lists}");
        assert_eq!(outdated_code(&sys, Some("npm")), 1, "{lists}");
        assert_eq!(upgrade(&sys, &[], &[]).code, 1, "{lists}");
        assert_ne!(upgrade(&sys, &["npm"], &[]).code, 0, "{lists}");
        let (ctx, mut state) = load(&sys);
        let survey = commands::version_survey(&ctx, &mut state).unwrap();
        assert!(!survey.unchecked.is_empty(), "{lists}");
        assert_eq!(changes(&sys), Vec::<String>::new());
    }
    let sys = broken_mac(EVERYTHING);
    assert_eq!(upgrade(&sys, &["npm/typescript"], &[]).code, 1);
}

#[test]
fn a_tool_that_is_not_installed_is_no_broken_tool() {
    let sys = bare_mac("");
    for tool in [
        "npm",
        "uv",
        "go",
        "code",
        "codium",
        "cursor",
        "code-insiders",
    ] {
        sys.without_tool(tool);
    }
    assert_eq!(outdated_code(&sys, None), 0);
    assert_eq!(upgrade(&sys, &[], &[]).code, 0);
}

#[test]
fn broken_scenario() {
    if !child() {
        return;
    }
    let sys = broken_mac("npm = [\"typescript\"]\n");
    outdated_code(&sys, None);
    upgrade(&sys, &[], &[]);
}

#[test]
fn a_broken_tool_is_named_with_what_it_said() {
    let out = printed!("broken_scenario");
    for line in [
        "npm did not answer, so these are left out: typescript (dyld: Library not loaded: libicui18n.77.dylib)",
        "uv did not answer, so its packages are left out (dyld: Library not loaded",
        "go did not answer, so its packages are left out (go env failed)",
        "1 package, go, uv and vscode could not be checked",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
}

#[test]
fn broken_midway_scenario() {
    if !child() {
        return;
    }
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(NPM_PUT, 1, "npm error code EIO\n");
    sys.set_output_after(NPM_PUT, NPM_LS, 134, DYLD);
    assert_eq!(upgrade(&sys, &[], &[]).code, 1);
}

#[test]
fn a_package_is_not_called_gone_when_its_tool_broke_midway() {
    let out = printed!("broken_midway_scenario");
    assert!(!out.contains("no longer installed"), "{out}");
    assert!(!out.contains("installs it again"), "{out}");
}

#[test]
fn one_unreachable_npm_package_leaves_out_only_itself() {
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(NPM_ASK, 1, LOGIN);
    sys.set_output(&format!("{NPM_ASK} @angular/cli"), 1, LOGIN);
    assert_eq!(upgrade(&sys, &["typescript"], &[]).code, 0);
    let alone = |c: &String| c == NPM_ASK || c.ends_with("@angular/cli");
    assert!(!sys.calls().iter().any(alone), "{:?}", sys.calls());
    let sys = bare_mac("");
    with_npm(&sys);
    sys.set_output(NPM_ASK, 1, LOGIN);
    sys.set_output(&format!("{NPM_ASK} @angular/cli"), 1, LOGIN);
    let done = upgrade(&sys, &[], &[]);
    assert_eq!((done.code, changes(&sys)), (1, vec![NPM_PUT.to_string()]));
}

#[test]
fn one_unreachable_go_module_leaves_out_only_itself() {
    let tidy = "/Users/test/go/bin/tidy: go1.27.4\n\tpath\texample.org/tidy\n\tmod\texample.org/tidy\tv1.0.0\th1:abc=\n";
    let ask = "go list -C / -e -m -json example.org/tidy@latest";
    for (names, code) in [(&["wire"][..], 0), (&[], 1)] {
        let sys = bare_mac("");
        with_go(&sys);
        sys.add_file(Path::new("/Users/test/go/bin/tidy"), b"binary");
        sys.set_output("go version -m /Users/test/go/bin/tidy", 0, tidy);
        sys.hang(ask);
        assert_eq!(upgrade(&sys, names, &[]).code, code, "{names:?}");
        assert_eq!(changes(&sys), [GO_PUT], "{names:?}");
        assert_eq!(sys.called(ask), names.is_empty(), "{names:?}");
    }
}

#[test]
fn a_linked_npm_folder_without_a_version_stays_without_a_warning() {
    let sys = bare_mac("");
    let linked = r#"{"dependencies":{"my-tool":{"resolved":"file:../../../code/my-tool"}}}"#;
    sys.set_output(NPM_LS, 0, linked);
    assert_eq!(outdated_code(&sys, Some("npm")), 0);
    assert_eq!(upgrade(&sys, &["npm/my-tool"], &[]).code, 0);
    assert!(!sys.called("npm outdated"), "{:?}", sys.calls());
}
