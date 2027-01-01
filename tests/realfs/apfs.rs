use crate::support::{child, printed, ONLY_PACKAGES};
use anyhow::Result;
use heimr::commands;
use heimr::commands::ApplyOptions;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::state::State;
use heimr::system::{Lock, Output, RealSystem, System};
use std::path::{Component, Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("heimr-apfs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(&dir).unwrap()
}

fn answers(sys: &dyn System, base: &Path) -> Vec<String> {
    let at = |rel: &str| base.join(rel);
    let short = |p: &Path| {
        p.strip_prefix(base)
            .map(|r| r.display().to_string())
            .unwrap_or_else(|_| p.display().to_string())
    };
    let text = |r: anyhow::Result<Option<Vec<u8>>>| match r {
        Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
        Ok(None) => "none".into(),
        Err(_) => "error".into(),
    };
    let mut out = vec![
        format!("exists {}", sys.exists(&at("real/sub/FILE.TXT"))),
        format!("exists dangling {}", sys.exists(&at("gone/x"))),
        format!("dangling is a folder {}", sys.is_dir(&at("gone"))),
        format!("dangling is a link {}", sys.is_symlink(&at("gone"))),
        format!("folder with only a link {}", sys.is_dir(&at("only"))),
        format!("dir through link {}", sys.is_dir(&at("LINK"))),
        format!("link {}", sys.is_symlink(&at("link"))),
        format!("link in other case {}", sys.is_symlink(&at("Link"))),
        format!("below link {}", sys.is_symlink(&at("link/sub"))),
        format!("file link {}", sys.is_symlink(&at("file-link"))),
        format!(
            "read through link {}",
            text(sys.read(&at("LINK/SUB/file.txt")))
        ),
        format!("read file link {}", text(sys.read(&at("file-link")))),
        format!("files {:?}", sys.list_files(base).unwrap()),
        format!(
            "entries {:?}",
            sys.list_dir(base)
                .unwrap()
                .iter()
                .map(|p| short(p))
                .collect::<Vec<_>>()
        ),
        format!("resolve {}", short(&sys.resolve(&at("real/SUB/file.txt")))),
        format!(
            "resolve missing {}",
            short(&sys.resolve(&at("real/New.txt")))
        ),
        format!(
            "write file link {}",
            sys.write(&at("file-link"), b"x", None).is_err()
        ),
        format!(
            "write folder link {}",
            sys.write(&at("link"), b"x", None).is_err()
        ),
    ];
    sys.write(&at("real/sub/FILE.TXT"), b"new", None).unwrap();
    out.push(format!(
        "after write {:?}",
        sys.list_files(&at("real")).unwrap()
    ));
    out.push(format!(
        "content {}",
        text(sys.read(&at("Real/Sub/File.txt")))
    ));
    sys.rename(&at("real/sub/File.txt"), &at("real/sub/file.txt"))
        .unwrap();
    out.push(format!(
        "after rename {:?}",
        sys.list_files(&at("real")).unwrap()
    ));
    sys.write(&at("link/sub/more.txt"), b"more", None).unwrap();
    out.push(format!(
        "written through link {}",
        text(sys.read(&at("real/sub/more.txt")))
    ));
    out.push(format!("removed link {}", sys.remove(&at("link")).unwrap()));
    out.push(format!(
        "target remains {}",
        sys.exists(&at("real/sub/more.txt"))
    ));
    out.push(format!("link gone {}", sys.is_dir(&at("link"))));
    sys.write(&at("modes"), b"a", Some(0o640)).unwrap();
    sys.write(&at("modes"), b"b", None).unwrap();
    out.push(format!("mode kept {:?}", sys.mode_of(&at("modes"))));
    sys.write(&at("modes"), b"c", Some(0o600)).unwrap();
    out.push(format!("mode named {:?}", sys.mode_of(&at("modes"))));
    out.push(format!(
        "files at the end {:?}",
        sys.list_files(base).unwrap()
    ));
    out
}

#[test]
fn the_fake_answers_like_the_real_file_system() {
    let base = scratch("parity");
    std::fs::create_dir_all(base.join("Real/Sub")).unwrap();
    std::fs::write(base.join("Real/Sub/File.txt"), b"hello").unwrap();
    std::os::unix::fs::symlink(base.join("Real"), base.join("link")).unwrap();
    std::fs::write(base.join("target.txt"), b"target").unwrap();
    std::os::unix::fs::symlink(base.join("target.txt"), base.join("file-link")).unwrap();
    std::os::unix::fs::symlink(base.join("missing"), base.join("gone")).unwrap();
    std::fs::create_dir_all(base.join("only")).unwrap();
    std::os::unix::fs::symlink(base.join("Real"), base.join("only/inner")).unwrap();
    let real = answers(&RealSystem, &base);
    let _ = std::fs::remove_dir_all(&base);

    let fake = FakeSystem::new("Air");
    let base = Path::new("/scratch");
    fake.add_file(&base.join("Real/Sub/File.txt"), b"hello");
    fake.add_dir_link(&base.join("link"), &base.join("Real"));
    fake.add_file(&base.join("target.txt"), b"target");
    fake.add_symlink(&base.join("file-link"), b"target");
    fake.add_dir_link(&base.join("gone"), &base.join("missing"));
    fake.add_dir_link(&base.join("only/inner"), &base.join("Real"));
    let faked = answers(&fake, base);

    for (r, f) in real.iter().zip(&faked) {
        assert_eq!(r, f, "real:\n{real:#?}\nfake:\n{faked:#?}");
    }
    assert_eq!(real.len(), faked.len());
}

#[test]
fn a_link_added_later_takes_over_what_lay_below_its_path() {
    let fake = FakeSystem::new("Air");
    fake.add_file(Path::new("/repo/files/home/.config/app.toml"), b"a\n");
    fake.add_dir_link(
        Path::new("/repo/files/home/.config"),
        Path::new("/elsewhere/config"),
    );
    assert_eq!(
        fake.file(Path::new("/elsewhere/config/app.toml"))
            .as_deref(),
        Some(&b"a\n"[..])
    );
    assert_eq!(
        fake.file(Path::new("/repo/files/home/.config/app.toml"))
            .as_deref(),
        Some(&b"a\n"[..])
    );
    assert!(fake
        .list_files(Path::new("/repo/files/home"))
        .unwrap()
        .is_empty());
}

#[test]
fn trash_and_unreadable_paths_ignore_case() {
    let fake = FakeSystem::new("Air");
    fake.add_file(Path::new("/Users/test/Secret/key"), b"k");
    fake.set_unreadable(Path::new("/Users/test/Secret/key"));
    assert!(fake.read(Path::new("/users/TEST/secret/KEY")).is_err());
    fake.add_file(Path::new("/Users/test/Pictures/Old.jpg"), b"x");
    fake.run("/usr/bin/trash", &["/users/test/pictures/old.JPG"])
        .unwrap();
    assert!(!fake.exists(Path::new("/Users/test/Pictures/Old.jpg")));
}

const INFO_CALL: &str = "brew info --json=v2 --installed";

const EMPTY_INFO: &str = r#"{"formulae":[],"casks":[]}"#;

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

const INDEX: &str = "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json";

struct Apfs(FakeSystem);

impl Apfs {
    fn actual(&self, p: &Path) -> Option<PathBuf> {
        let mut cur = PathBuf::from("/");
        for c in p.components() {
            match c {
                Component::RootDir => {}
                Component::Normal(name) => {
                    let want = name.to_string_lossy().to_lowercase();
                    let hit = self.0.list_dir(&cur).ok()?.into_iter().find(|child| {
                        child
                            .file_name()
                            .is_some_and(|n| n.to_string_lossy().to_lowercase() == want)
                    })?;
                    cur = hit;
                }
                _ => return None,
            }
        }
        Some(cur)
    }
    fn mapped(&self, p: &Path) -> PathBuf {
        self.actual(p).unwrap_or_else(|| p.to_path_buf())
    }
}

impl System for Apfs {
    fn run(&self, cmd: &str, args: &[&str]) -> Result<Output> {
        self.0.run(cmd, args)
    }
    fn run_timeout(&self, cmd: &str, args: &[&str], secs: u64) -> Result<Output> {
        self.0.run_timeout(cmd, args, secs)
    }
    fn run_env(&self, cmd: &str, args: &[&str], env: &[(&str, &str)]) -> Result<Output> {
        self.0.run_env(cmd, args, env)
    }
    fn run_env_timeout(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        secs: u64,
    ) -> Result<Output> {
        self.0.run_env_timeout(cmd, args, env, secs)
    }
    fn run_inherit(&self, cmd: &str, args: &[&str]) -> Result<i32> {
        self.0.run_inherit(cmd, args)
    }
    fn run_input(&self, cmd: &str, args: &[&str], input: &[u8]) -> Result<Output> {
        self.0.run_input(cmd, args, input)
    }
    fn run_lines(
        &self,
        cmd: &str,
        args: &[&str],
        env: &[(&str, &str)],
        each: &mut dyn FnMut(Option<&str>),
    ) -> Result<i32> {
        self.0.run_lines(cmd, args, env, each)
    }
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>> {
        self.0.read(&self.mapped(path))
    }
    fn write(&self, path: &Path, data: &[u8], mode: Option<u32>) -> Result<()> {
        self.0.write(&self.mapped(path), data, mode)
    }
    fn append(&self, path: &Path, data: &[u8]) -> Result<()> {
        self.0.append(&self.mapped(path), data)
    }
    fn remove(&self, path: &Path) -> Result<bool> {
        self.0.remove(&self.mapped(path))
    }
    fn rename(&self, from: &Path, to: &Path) -> Result<()> {
        let Some(real) = self.actual(from) else {
            anyhow::bail!("rename {}: No such file or directory", from.display());
        };
        self.0.rename(&real, to)
    }
    fn try_lock(&self, path: &Path) -> Result<Option<Lock>> {
        self.0.try_lock(path)
    }
    fn temp_file(&self, name: &str, data: &[u8], mode: u32) -> Result<PathBuf> {
        self.0.temp_file(name, data, mode)
    }
    fn private_dir(&self, base: &Path, name: &str) -> Result<PathBuf> {
        self.0.private_dir(base, name)
    }
    fn remove_private_dir(&self, path: &Path) -> Result<()> {
        self.0.remove_private_dir(path)
    }
    fn resolve(&self, path: &Path) -> PathBuf {
        self.0.resolve(path)
    }
    fn mode_of(&self, path: &Path) -> Option<u32> {
        self.0.mode_of(&self.mapped(path))
    }
    fn exists(&self, path: &Path) -> bool {
        self.actual(path).is_some_and(|p| self.0.exists(&p))
    }
    fn is_dir(&self, path: &Path) -> bool {
        self.actual(path).is_some_and(|p| self.0.is_dir(&p))
    }
    fn is_symlink(&self, path: &Path) -> bool {
        self.0.is_symlink(&self.mapped(path))
    }
    fn list_files(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        self.0.list_files(&self.mapped(dir))
    }
    fn list_dir(&self, dir: &Path) -> Result<Vec<PathBuf>> {
        self.0.list_dir(&self.mapped(dir))
    }
    fn home(&self) -> PathBuf {
        self.0.home()
    }
    fn cargo_home(&self) -> PathBuf {
        self.0.cargo_home()
    }
    fn computer_name(&self) -> Result<String> {
        self.0.computer_name()
    }
    fn temp_dir(&self) -> PathBuf {
        self.0.temp_dir()
    }
}

fn index() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {},
        "casks": {"qbittorrent": {"desc": "Torrent client", "names": ["qBittorrent"], "version": "5.2.3",
                  "conflicts_with_args": {":cask": ["c0re100-qbittorrent", "qbittorrent@lt20"]},
                  "raw_artifacts": [[":app", ["qbittorrent.app"], {":target": "qBittorrent.app"}]]}}
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

const PLIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>5.1.0</string></dict></plist>"#;

#[test]
fn replace_scenario() {
    if !child() {
        return;
    }
    let fake = FakeSystem::new("TestMac");
    fake.add_file(
        Path::new("/repo/heimr.toml"),
        format!("{ONLY_PACKAGES}[packages]\ncasks = [\"qbittorrent\"]\n").as_bytes(),
    );
    fake.set_output("brew --version", 0, "Homebrew 7.0.7\n");
    fake.set_output(INFO_CALL, 0, EMPTY_INFO);
    fake.set_output("brew tap", 0, "");
    fake.add_file(Path::new(INDEX), index().as_bytes());
    fake.add_file(
        Path::new("/Applications/qbittorrent.app/Contents/Info.plist"),
        PLIST.as_bytes(),
    );
    for name in ["qbittorrent.app", "qBittorrent.app"] {
        fake.set_output(&format!("test -w /Applications/{name}"), 0, "");
    }
    fake.set_outputs_in_order(
        BUNDLE,
        &[
            (
                1,
                b"Error: It seems there is already an App at '/Applications/qBittorrent.app'.\n"
                    .to_vec(),
            ),
            (0, b"Installing qbittorrent\n".to_vec()),
        ],
    );
    let cached = "/Users/test/Library/Caches/Homebrew/downloads/qbittorrent-5.2.3.dmg";
    fake.set_output("brew --cache --cask qbittorrent", 0, format!("{cached}\n"));
    fake.add_file(Path::new(cached), b"dmg");
    let sys = Apfs(fake);
    let mut ctx = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("TestMac".into()),
        Some(PathBuf::from("/state.json")),
    )
    .expect("ctx");
    ctx.replace = true;
    let mut state = State::load(&sys, &ctx.state_path).unwrap();
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/qbittorrent"),
        ApplyOptions::default().all(true).yes(true),
    );
    println!("exit {code:?}");
    let bundles = sys
        .0
        .calls()
        .iter()
        .filter(|c| c.as_str() == BUNDLE)
        .count();
    println!("bundle runs: {bundles}");
    println!(
        "renames: {:?}",
        sys.0
            .calls()
            .iter()
            .filter(|c| c.starts_with("rename"))
            .collect::<Vec<_>>()
    );
}

#[test]
fn replace_moves_the_old_copy_aside_and_installs() {
    let out = printed!("replace_scenario");
    assert!(out.contains("bundle runs: 2"), "{out}");
}
