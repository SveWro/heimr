use std::path::{Path, PathBuf};
use std::process::Command;

const PACKAGES_OFF: &str = "[machine.T]\n\n[manage]\npackages = false\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heimr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("repo")).unwrap();
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(dir.join("repo/heimr.toml"), PACKAGES_OFF).unwrap();
    dir
}

fn placed(at: &Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_heimr"), at).unwrap();
}

fn run(dir: &Path, exe: &Path, args: &[&str]) -> (i32, String) {
    let path = format!(
        "{}:/usr/bin:/bin:/usr/sbin:/sbin",
        dir.join("bin").display()
    );
    let o = Command::new(exe)
        .args(args)
        .arg("--repo")
        .arg(dir.join("repo"))
        .args(["--machine", "T", "--state"])
        .arg(dir.join("state.json"))
        .env("PATH", path)
        .env("NO_COLOR", "1")
        .env("HEIMR_HOME", dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    );
    (o.status.code().unwrap_or(-1), text)
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(cwd)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

#[test]
fn a_heimr_from_homebrew_says_how_to_update_it_while_packages_are_off() {
    let dir = folder("self-homebrew");
    let exe = dir.join("Cellar/heimr/1.0/bin/heimr");
    placed(&exe);
    let (code, out) = run(&dir, &exe, &["upgrade", "heimr", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("packages are off under [manage]"), "{out}");
    assert!(out.contains("brew upgrade heimr"), "{out}");
    assert!(!out.contains("No package is named"), "{out}");

    let (code, out) = run(&dir, &exe, &["upgrade", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("so heimr itself is left out; brew update && brew upgrade heimr updates it"),
        "{out}"
    );

    let brew = dir.join("bin/brew");
    std::fs::write(&brew, "#!/bin/sh\necho '{\"formulae\":[],\"casks\":[]}'\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&brew, mode).unwrap();
    let (_, out) = run(&dir, &exe, &["doctor", "--interfaces"]);
    assert!(
        out.contains("heimr upgrade leaves this heimr unchanged"),
        "{out}"
    );
    assert!(!out.contains("heimr updates through Homebrew"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

fn tool(dir: &Path, name: &str, script: &str) {
    let at = dir.join("bin").join(name);
    std::fs::write(&at, format!("#!/bin/sh\n{script}")).unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&at, mode).unwrap();
}

#[test]
fn crates_io_is_asked_for_several_crates_at_once() {
    let dir = folder("crates-at-once");
    let exe = dir.join("heimr");
    placed(&exe);
    std::fs::write(
        dir.join("repo/heimr.toml"),
        "[machine.T]\n\n[manage]\ndefaults = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n",
    )
    .unwrap();
    tool(&dir, "brew", "echo '{\"formulae\":[],\"casks\":[]}'\n");
    let asked = dir.join("asked");
    std::fs::create_dir_all(&asked).unwrap();
    tool(
        &dir,
        "curl",
        &format!(
            r#"cd '{}'
: > $$
tries=0
while [ "$(ls | wc -l)" -eq 2 ]; do
  tries=$((tries + 1))
  [ $tries -gt 100 ] && exit 28
  sleep 0.1
done
printf 200 >&2
echo '{{"vers":"2.0.0","yanked":false}}'
"#,
            asked.display()
        ),
    );
    std::fs::create_dir_all(dir.join(".cargo")).unwrap();
    let from = "registry+https://github.com/rust-lang/crates.io-index";
    std::fs::write(
        dir.join(".cargo/.crates2.json"),
        format!(
            r#"{{"installs":{{"aaaa 1.0.0 ({from})":{{}},"bbbb 1.0.0 ({from})":{{}},"cccc 1.0.0 ({from})":{{}}}}}}"#
        ),
    )
    .unwrap();
    let (code, out) = run(&dir, &exe, &["status", "--outdated"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("3 of 3 packages have a newer version."),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_heimr_that_upgrade_cannot_update_is_not_called_current() {
    let dir = folder("self-copies");
    let exe = dir.join(".cargo/bin/heimr");
    placed(&exe);
    let named = |exe: &Path| run(&dir, exe, &["upgrade", "heimr", "--yes"]);
    let cannot = |exe: &Path, reason: &str, command: &str| {
        let (code, out) = named(exe);
        assert_eq!(code, 2, "{out}");
        assert!(
            out.contains("heimr upgrade cannot update this heimr"),
            "{out}"
        );
        assert!(out.contains(reason), "{reason}\n{out}");
        assert!(out.contains(command), "{command}\n{out}");
        assert!(!out.contains("nothing newer"), "{out}");
        let (code, out) = run(&dir, exe, &["upgrade", "--yes"]);
        assert_eq!(code, 0, "{out}");
        let (code, out) = run(&dir, exe, &["upgrade", "--except", "heimr", "--yes"]);
        assert_eq!(code, 0, "{out}");
        assert!(!out.contains("nothing newer"), "{out}");
    };
    cannot(
        &exe,
        "the way the installer script leaves it",
        "run that script again",
    );
    let copy = dir.join(".local/bin/heimr");
    placed(&copy);
    cannot(&copy, "neither Homebrew nor cargo has a record", "");
    std::fs::write(dir.join(".local/bin/.heimr-copied"), "Studio\n").unwrap();
    cannot(
        &copy,
        "heimr fleet on Studio copied it",
        "heimr fleet upgrade --ssh --yes",
    );

    let record = |source: &str| {
        let text = format!(r#"{{"installs":{{"heimr 0.3.0 ({source})":{{}}}}}}"#);
        std::fs::write(dir.join(".cargo/.crates2.json"), text).unwrap();
    };
    let source = dir.join("source");
    std::fs::create_dir_all(&source).unwrap();
    record(&format!("path+file://{}", source.display()));
    cannot(
        &exe,
        "heimr is built from ~/source, which is not a Git repository",
        "unpack a newer release and build it",
    );
    let (_, out) = named(&exe);
    assert!(!out.contains("pull"), "{out}");
    std::fs::create_dir_all(source.join(".git")).unwrap();
    cannot(
        &exe,
        "heimr is built from ~/source",
        &format!("cargo install --path {} --locked", source.display()),
    );
    record("registry+https://github.com/rust-lang/crates.io-index");
    let index = r#"printf 200 >&2; echo '{"vers":"0.3.0","yanked":false}'"#;
    tool(&dir, "curl", index);
    let (code, out) = named(&exe);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("heimr itself has nothing newer"), "{out}");

    record("git+file:///nowhere/heimr?rev=aaaaaaa#aaaaaaa");
    let (code, out) = named(&exe);
    assert_eq!(code, 0, "{out}");
    let pinned =
        "heimr is pinned to one commit of file:///nowhere/heimr, so heimr upgrade leaves it";
    assert!(out.contains(pinned), "{out}");
    assert!(!out.contains("nothing newer"), "{out}");

    record("git+file:///nowhere/heimr#aaaaaaa");
    let (code, out) = named(&exe);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("did not answer"), "{out}");
    assert!(!out.contains("nothing newer"), "{out}");

    record("git+https://me:s3cret@127.0.0.1:1/heimr#aaaaaaa");
    let (_, out) = run(&dir, &exe, &["upgrade", "heimr", "--yes", "--verbose"]);
    assert!(
        out.contains("https://***@127.0.0.1:1/heimr did not answer"),
        "{out}"
    );
    assert!(out.contains("ls-remote"), "{out}");
    assert!(!out.contains("s3cret"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_older_cargo_record_does_not_hide_the_version_that_runs() {
    let dir = folder("self-cargo");
    let exe = dir.join(".cargo/bin/heimr");
    placed(&exe);
    let origin = dir.join("origin");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--quiet"]);
    git(
        &origin,
        &["commit", "--quiet", "--allow-empty", "-m", "one"],
    );
    let rev = git(&origin, &["rev-parse", "HEAD"]);
    let own = env!("CARGO_PKG_VERSION");
    git(&origin, &["tag", &format!("v{own}")]);
    std::fs::write(
        dir.join(".cargo/.crates2.json"),
        format!(
            r#"{{"installs":{{"heimr 0.0.1 (git+file://{}?tag=v0.0.1#{rev})":{{"features":[]}}}}}}"#,
            origin.display()
        ),
    )
    .unwrap();
    let (code, out) = run(&dir, &exe, &["status", "--outdated"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("heimr itself"), "{out}");

    let (code, out) = run(&dir, &exe, &["upgrade", "sverre/tap/heimr", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("heimr itself has nothing newer"), "{out}");

    git(&origin, &["tag", "v999.0.0"]);
    let (_, out) = run(&dir, &exe, &["upgrade", "--except", "sverre/tap/heimr"]);
    assert!(out.contains("left out with --except: heimr"), "{out}");
    let (_, out) = run(&dir, &exe, &["status", "--outdated"]);
    let row = out
        .lines()
        .find(|l| l.contains("heimr itself"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(row.contains(own) && row.contains("999.0.0"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
