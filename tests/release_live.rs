use heimr::ctx::Ctx;
use heimr::release::{self, Wanted};
use heimr::system::RealSystem;
use std::path::{Path, PathBuf};
use std::process::Command;

fn git(cwd: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn signing(key: &Path) -> [String; 4] {
    [
        "-c".into(),
        "gpg.format=ssh".into(),
        "-c".into(),
        format!("user.signingkey={}", key.display()),
    ]
}

fn signed(cwd: &Path, key: &Path, args: &[&str]) -> String {
    let mut full: Vec<String> = signing(key).to_vec();
    full.extend(args.iter().map(|a| a.to_string()));
    let refs: Vec<&str> = full.iter().map(String::as_str).collect();
    git(cwd, &refs)
}

fn commit(cwd: &Path, name: &str, key: Option<&Path>) -> String {
    std::fs::write(cwd.join(name), name).unwrap();
    git(cwd, &["add", name]);
    match key {
        Some(k) => signed(cwd, k, &["commit", "--quiet", "-S", "-m", name]),
        None => git(cwd, &["commit", "--quiet", "-m", name]),
    };
    git(cwd, &["rev-parse", "HEAD"])
}

fn listed(url: &str, checked: &Path, args: &[&str]) -> String {
    let o = Command::new("git")
        .arg("ls-remote")
        .arg(url)
        .args(args)
        .envs(release::redirect(url, checked))
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn leftovers(tmp: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(tmp)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().contains("heimr-release."))
        .collect()
}

#[test]
fn only_a_release_signed_by_a_trusted_key_is_handed_to_cargo() {
    let dir = std::env::temp_dir().join(format!("heimr-release-live-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["home", "tmp", "repo", "origin"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    std::fs::write(
        dir.join("gitconfig"),
        "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n[tag]\n\tgpgsign = false\n",
    )
    .unwrap();
    std::env::set_var("GIT_CONFIG_GLOBAL", dir.join("gitconfig"));
    std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
    std::env::set_var("HOME", dir.join("home"));
    std::env::set_var("HEIMR_HOME", dir.join("home"));
    std::env::set_var("TMPDIR", dir.join("tmp"));
    for name in [
        "SSH_AUTH_SOCK",
        "GIT_CONFIG_COUNT",
        "GIT_CONFIG_KEY_0",
        "GIT_CONFIG_VALUE_0",
        "GIT_DIR",
    ] {
        std::env::remove_var(name);
    }
    for name in ["release", "stranger"] {
        let o = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", ""])
            .arg("-C")
            .arg(format!("{name}@test"))
            .arg("-f")
            .arg(dir.join(name))
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    }
    let key = dir.join("release");
    let stranger = dir.join("stranger");
    let origin = dir.join("origin");
    git(&origin, &["init", "--quiet"]);
    let base = commit(&origin, "one", Some(&key));
    signed(&origin, &key, &["tag", "-s", "v1.0.0", "-m", "v1.0.0"]);
    signed(&origin, &stranger, &["tag", "-s", "v1.1.0", "-m", "v1.1.0"]);
    git(&origin, &["tag", "-a", "v1.2.0", "-m", "v1.2.0"]);
    git(&origin, &["tag", "v1.3.0"]);
    let first = git(&origin, &["rev-parse", "refs/tags/v1.0.0"]);
    git(&origin, &["update-ref", "refs/tags/v2.0.0", &first]);
    let tip = commit(&origin, "two", Some(&key));
    git(&origin, &["checkout", "--quiet", "-b", "plain", &base]);
    commit(&origin, "three", None);
    git(&origin, &["checkout", "--quiet", "--orphan", "side"]);
    commit(&origin, "four", Some(&key));
    git(&origin, &["checkout", "--quiet", "main"]);
    let url = format!("file://{}", origin.display());

    std::fs::write(dir.join("repo/heimr.toml"), "[machine.T]\n").unwrap();
    let sys = RealSystem;
    let ctx = Ctx::load(
        &sys,
        Some(dir.join("repo")),
        Some("T".into()),
        Some(dir.join("state/state.json")),
    )
    .unwrap();

    let tag = |name: &'static str| Wanted::Tag { name, since: "" };
    let err = release::fetch_verified(&ctx, &url, &tag("v1.0.0")).unwrap_err();
    assert!(
        format!("{err:#}").contains("heimr release trust"),
        "{err:#}"
    );
    release::trust(
        &ctx,
        &[dir.join("release.pub").to_string_lossy().into_owned()],
    )
    .unwrap();

    let release_of = |name| Wanted::Tag { name, since: &base };
    let checked = release::fetch_verified(&ctx, &url, &release_of("v1.0.0")).unwrap();
    let seen = listed(&url, &checked, &[]);
    assert!(seen.contains("refs/tags/v1.0.0"), "{seen}");
    assert!(!seen.contains("refs/tags/v1.1.0"), "{seen}");
    assert!(!seen.contains("refs/heads/main"), "{seen}");
    release::clean(&ctx, &checked);
    assert!(!checked.exists());

    for (tag, why) in [
        ("v1.1.0", "is not signed by a key"),
        ("v1.2.0", "is not signed by a key"),
        ("v1.3.0", "is not signed by a key"),
        ("v2.0.0", "an older release under a new name"),
        ("v9.9.9", "failed"),
    ] {
        let err = release::fetch_verified(&ctx, &url, &release_of(tag)).unwrap_err();
        assert!(format!("{err:#}").contains(why), "{tag}: {err:#}");
    }

    let foreign = dir.join("foreign");
    std::fs::create_dir_all(&foreign).unwrap();
    git(&foreign, &["init", "--quiet"]);
    commit(&foreign, "elsewhere", Some(&key));
    signed(&foreign, &key, &["tag", "-s", "v3.0.0", "-m", "v3.0.0"]);
    git(
        &foreign,
        &[
            "push",
            "--quiet",
            &origin.to_string_lossy(),
            "refs/tags/v3.0.0",
        ],
    );
    let err = release::fetch_verified(&ctx, &url, &release_of("v3.0.0")).unwrap_err();
    assert!(
        format!("{err:#}").contains("does not build on the installed commit"),
        "{err:#}"
    );

    let checked = release::fetch_verified(
        &ctx,
        &url,
        &Wanted::Branch {
            name: "main",
            since: &base,
        },
    )
    .unwrap();
    let seen = listed(&url, &checked, &["refs/heads/main"]);
    assert!(seen.starts_with(&tip), "{seen}");
    release::clean(&ctx, &checked);

    for (name, why) in [
        ("plain", "is not signed by a key"),
        ("side", "does not build on the installed commit"),
    ] {
        let err = release::fetch_verified(&ctx, &url, &Wanted::Branch { name, since: &base })
            .unwrap_err();
        assert!(format!("{err:#}").contains(why), "{name}: {err:#}");
    }

    let checked = release::fetch_verified(&ctx, &url, &Wanted::Default { since: &base }).unwrap();
    let seen = listed(&url, &checked, &["HEAD"]);
    assert!(seen.starts_with(&tip), "{seen}");
    release::clean(&ctx, &checked);

    let config = std::fs::read_to_string(dir.join("gitconfig")).unwrap();
    std::fs::write(
        dir.join("gitconfig"),
        format!("{config}[safe]\n\tbareRepository = explicit\n"),
    )
    .unwrap();
    let checked = release::fetch_verified(&ctx, &url, &release_of("v1.0.0")).unwrap();
    release::clean(&ctx, &checked);
    std::fs::write(dir.join("gitconfig"), &config).unwrap();

    let liar = dir.join("liar.sh");
    std::fs::write(
        &liar,
        "#!/bin/sh\ngood='Good \"git\" signature for release0 with ED25519 key SHA256:x'\ncase \"$*\" in\n*find-principals*) echo release0 ;;\n*verify*) echo \"$good\"; echo \"$good\" >&2 ;;\nesac\nexit 0\n",
    )
    .unwrap();
    let mut mode = std::fs::metadata(&liar).unwrap().permissions();
    std::os::unix::fs::PermissionsExt::set_mode(&mut mode, 0o755);
    std::fs::set_permissions(&liar, mode).unwrap();
    let config = std::fs::read_to_string(dir.join("gitconfig")).unwrap();
    std::fs::write(
        dir.join("gitconfig"),
        format!("{config}[gpg \"ssh\"]\n\tprogram = {}\n", liar.display()),
    )
    .unwrap();
    let err = release::fetch_verified(&ctx, &url, &release_of("v1.1.0")).unwrap_err();
    assert!(
        format!("{err:#}").contains("is not signed by a key"),
        "{err:#}"
    );
    std::fs::write(dir.join("gitconfig"), &config).unwrap();

    git(
        &dir,
        &[
            "clone",
            "--quiet",
            "--mirror",
            &origin.to_string_lossy(),
            "mirror",
        ],
    );
    let config = std::fs::read_to_string(dir.join("gitconfig")).unwrap();
    let rule = format!(
        "[url \"file://{}\"]\n\tinsteadOf = {url}\n",
        dir.join("mirror").display()
    );
    std::fs::write(dir.join("gitconfig"), format!("{config}{rule}")).unwrap();
    let checked = release::fetch_verified(&ctx, &url, &release_of("v1.0.0")).unwrap();
    let seen = listed(&url, &checked, &[]);
    assert!(seen.contains("refs/tags/v1.0.0"), "{seen}");
    assert!(!seen.contains("refs/tags/v1.1.0"), "{seen}");
    release::clean(&ctx, &checked);

    let cargo_db = dir.join("cargo/git/db/heimr");
    git(
        &dir,
        &["init", "--quiet", "--bare", &cargo_db.to_string_lossy()],
    );
    std::fs::write(dir.join("elsewhere.gitconfig"), &rule).unwrap();
    std::fs::write(
        dir.join("gitconfig"),
        format!(
            "{config}[includeIf \"gitdir:{}/\"]\n\tpath = {}\n",
            std::fs::canonicalize(dir.join("cargo/git"))
                .unwrap()
                .display(),
            dir.join("elsewhere.gitconfig").display()
        ),
    )
    .unwrap();
    let checked = release::fetch_verified(&ctx, &url, &release_of("v1.0.0")).unwrap();
    let plain = git(&cargo_db, &["ls-remote", "--get-url", &url]);
    assert!(plain.contains("mirror"), "the rule applies there: {plain}");
    let o = Command::new("git")
        .current_dir(&cargo_db)
        .args(["ls-remote", "--get-url", &url])
        .envs(release::redirect(&url, &checked))
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&o.stdout).trim(),
        format!("file://{}", checked.display())
    );
    release::clean(&ctx, &checked);
    std::fs::write(dir.join("gitconfig"), config).unwrap();

    assert!(leftovers(&dir.join("tmp")).is_empty());
    let mode = std::os::unix::fs::PermissionsExt::mode(
        &std::fs::metadata(release::signers_path(&ctx))
            .unwrap()
            .permissions(),
    );
    assert_eq!(mode & 0o777, 0o600);
    let _ = std::fs::remove_dir_all(&dir);
}
