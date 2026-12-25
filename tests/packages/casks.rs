use crate::support::{child, dict, load, printed, s, setup_as, xml, ONLY_PACKAGES};
use heimr::bootstrap::BootstrapOptions;
use heimr::casks::Pin;
use heimr::casks::{interpolate, major, parse_cask, pin_text};
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::fake::FakeSystem;
use heimr::search::AddOptions;
use std::path::Path;

const OFFICIAL: &str = r##"cask "nova" do
  version "14.1"
  sha256 "80d090495a4b43b78e8558ddc161fd30adafdac287b7a8cafdd9c7fd9cc9940f"

  url "https://panic.com/download/nova/Nova%20#{version}.zip",
      user_agent: :browser
  name "Panic Nova"
  desc "Native code editor"
  homepage "https://nova.app/"

  livecheck do
    url "https://circle.panic.com/nova/appcast.xml"
    strategy :sparkle
  end

  auto_updates true
  depends_on macos: ">= :sequoia"

  app "Nova.app"
  binary "#{appdir}/Nova.app/Contents/SharedSupport/nova"
end
"##;

#[test]
fn cask_parsing_and_pinning() {
    let c = parse_cask(OFFICIAL);
    assert_eq!(c.token, "nova");
    assert_eq!(c.version.as_deref(), Some("14.1"));
    assert_eq!(
        c.url.as_deref(),
        Some("https://panic.com/download/nova/Nova%20#{version}.zip")
    );
    assert_eq!(major("12.4"), "12");
    assert_eq!(major("2026.5,123"), "2026");
    assert_eq!(
        interpolate("https://x/#{version.major}/v#{version}.zip", "12.4").unwrap(),
        "https://x/12/v12.4.zip"
    );
    assert_eq!(
        interpolate(
            "https://x/#{version.csv.first}/#{version.after_comma}",
            "1.2,99"
        )
        .unwrap(),
        "https://x/1.2/99"
    );
    assert!(interpolate("https://x/#{version.weird}", "1").is_err());
    let pinned = pin_text(OFFICIAL, "nova", "nova@12", "12.4", Some("abc")).unwrap();
    assert!(pinned.contains("cask \"nova@12\" do"), "{pinned}");
    assert!(pinned.contains("  version \"12.4\"\n"), "{pinned}");
    assert!(pinned.contains("  sha256 \"abc\"\n"), "{pinned}");
    assert!(
        pinned.contains("  conflicts_with cask: \"nova\"\n"),
        "{pinned}"
    );
    assert!(
        pinned.contains(
            "livecheck do
    skip \"pinned to 12.4\"
  end"
        ),
        "an existing livecheck is replaced: {pinned}"
    );
    assert_eq!(pinned.matches("livecheck do").count(), 1, "{pinned}");
    assert!(!pinned.contains("url :url"), "{pinned}");
    let no_check = pin_text(OFFICIAL, "nova", "nova@12", "12.4", None).unwrap();
    assert!(no_check.contains("  sha256 :no_check\n"), "{no_check}");
    let plain = "cask \"tool\" do\n  version \"1.0\"\n  sha256 \"x\"\n\n  url \"https://x/#{version}.zip\"\n  homepage \"https://x/\"\n\n  app \"Tool.app\"\nend\n";
    let p = pin_text(plain, "tool", "tool@1", "1.0", None).unwrap();
    assert!(
        p.contains("  livecheck do\n    skip \"pinned to 1.0\"\n  end\n"),
        "{p}"
    );
    assert!(pin_text(plain, "other", "other@1", "1.0", None).is_err());
    let bare = "cask \"tool\" do\n  version \"1.0\"\n  sha256 \"x\"\n  url \"https://x/#{version}.zip\"\n\n  app \"Tool.app\"\nend\n";
    let b = pin_text(bare, "tool", "tool@1", "1.0", None).unwrap();
    assert!(
        b.contains("conflicts_with cask: \"tool\"")
            && b.contains("skip \"pinned to 1.0\"")
            && b.trim_end().ends_with("end"),
        "{b}"
    );
}

#[test]
fn tap_in_brewfile_and_add_resolves_own_cask() {
    use heimr::areas::packages::brewfile;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n\n[packages]\ncasks = [\"stats\"]\n",
    );
    sys.set_output(
        "git -C /repo remote get-url origin",
        0,
        "ssh://git.example/me/heimr.git\n",
    );
    sys.add_file(
        Path::new("/repo/Casks/nova@12.rb"),
        pin_text(OFFICIAL, "nova", "nova@12", "12.4", None)
            .unwrap()
            .as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(
        ctx.tap,
        Some(("me/mac".into(), "ssh://git.example/me/heimr.git".into()))
    );
    let bf = brewfile(&ctx.desired, &ctx.home, None);
    assert!(
        bf.starts_with("tap \"me/mac\", \"ssh://git.example/me/heimr.git\", trusted: true\n"),
        "{bf}"
    );
    heimr::search::add(&ctx, &mut state, "nova@12", AddOptions::default(), "shared").unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains("casks = [\"me/mac/nova@12\", \"stats\"]"),
        "{text}"
    );
    assert_eq!(state.get("packages/cask/me/mac/nova@12"), Some("<absent>"));
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(
        ctx.desired.taps[0].url.as_deref(),
        Some("https://example/x.git")
    );
    assert!(
        !ctx.desired.taps[0].trusted,
        "an explicit url is not trusted on its own"
    );
}

#[test]
fn cask_pin_end_to_end() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n",
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    sys.set_download(
        "https://panic.com/download/nova/Nova%2012.4.zip",
        b"ZIPDATA",
    );
    let (ctx, mut state) = load(&sys);
    let code = heimr::casks::pin(&ctx, &mut state, Pin::new("nova", "12.4"), "shared").unwrap();
    assert_eq!(code, 0);
    let file = sys
        .file_text(Path::new("/repo/Casks/nova@12.rb"))
        .expect("cask written");
    assert!(
        file.contains("cask \"nova@12\" do") && file.contains("version \"12.4\""),
        "{file}"
    );
    let expected = heimr::areas::files::sha256(b"ZIPDATA");
    assert!(file.contains(&format!("sha256 \"{expected}\"")), "{file}");
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(text.contains("casks = [\"me/mac/nova@12\"]"), "{text}");
    assert_eq!(state.get("packages/cask/me/mac/nova@12"), Some("<absent>"));
    assert_eq!(heimr::casks::official_url("font-fira-code"), "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/font/font-f/font-fira-code.rb");
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    let (ctx, mut state) = load(&sys);
    assert!(heimr::casks::pin(
        &ctx,
        &mut state,
        Pin::new("nova", "12.4").no_verify(true),
        "shared"
    )
    .is_err());
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[packages]\ncasks = [\"me/mac/gone@1\"]\n");
    let (ctx, _) = load(&sys);
    assert_eq!(heimr::commands::check(&ctx, false).unwrap(), 1);
}

#[test]
fn cask_pin_refuses_a_version_that_is_not_plain() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"ssh://x/y.git\"\n",
    );
    let (ctx, mut state) = load(&sys);
    for version in ["12\"; system(\"x\")", "1/2", "#{x}", ""] {
        let err = heimr::casks::pin(
            &ctx,
            &mut state,
            Pin::new("nova", version).no_verify(true),
            "shared",
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("is not a version heimr can pin"),
            "{err:#}"
        );
    }
    assert!(!sys.called("curl"), "{:?}", sys.calls());
    assert!(!sys.called("write /repo/Casks"), "{:?}", sys.calls());
}

fn index_json() -> String {
    let payload = serde_json::json!({
        "metadata": {"generated_at": 1},
        "formulae": {"wireshark": {"desc": "Network analyzer", "executables": ["tshark", "dumpcap"]}},
        "casks": {
            "wireshark-app": {"desc": "Network protocol analyzer", "names": ["Wireshark"], "version": "4.6.8", "auto_updates": true,
                              "raw_artifacts": [[":app", ["Wireshark.app"]], [":binary", ["$APPDIR/Wireshark.app/Contents/MacOS/tshark", "$APPDIR/Wireshark.app/Contents/MacOS/dumpcap"]]]},
            "element": {"desc": "Matrix client", "names": ["Element"], "version": "1.0", "raw_artifacts": [[":app", ["Element.app"]]]},
            "stats": {"desc": "System monitor", "names": ["Stats"], "version": "3.0.16", "raw_artifacts": [[":app", ["Stats.app"]]]},
            "mactex": {"desc": "Full TeX Live distribution", "names": ["MacTeX"], "version": "2026", "raw_artifacts": [[":uninstall", {":pkgutil": "org.tug.mactex", ":delete": ["/Applications/TeX", "/Library/TeX"]}], [":pkg", ["mactex.pkg"]]]},
            "texshop": {"desc": "LaTeX editor", "names": ["TeXShop"], "version": "5", "raw_artifacts": [[":app", ["TeXShop.app"]]]},
            "mullvad-vpn": {"desc": "VPN client", "names": ["Mullvad VPN"], "version": "2026.5", "raw_artifacts": [[":pkg", ["MullvadVPN.pkg"]]]},
            "pycharm": {"desc": "Python IDE", "names": ["PyCharm"], "version": "2026.2", "raw_artifacts": [[":app", ["PyCharm.app"]]]},
            "pinta": {"desc": "Image editor", "names": ["Pinta"], "version": "3.1.2", "raw_artifacts": [[":app", ["Pinta.app"]]]},
            "prusa": {"desc": "Slicer", "names": ["PrusaSlicer"], "version": "2.9.6", "raw_artifacts": [[":app", ["Original Prusa Drivers/PrusaSlicer.app"]]]},
            "accordance": {"desc": "Bible study", "names": ["Accordance"], "version": "14", "raw_artifacts": [[":app", ["Accordance.app"]]]},
            "accordance@13": {"desc": "Bible study 13", "names": ["Accordance"], "version": "13", "raw_artifacts": [[":app", ["Accordance.app"]]]},
            "duo": {"desc": "Two apps", "names": ["Duo"], "version": "2.0", "raw_artifacts": [[":app", ["Duo.app"]], [":app", ["Duo Helper.app"]]]},
            "word": {"desc": "Word processor", "names": ["Microsoft Word"], "version": "16.90", "raw_artifacts": [[":uninstall", {":pkgutil": ["com.microsoft.pkg.licensing", "com.microsoft.package.Microsoft_Word.app"]}], [":pkg", ["Word.pkg"]]]},
            "excel": {"desc": "Spreadsheet", "names": ["Microsoft Excel"], "version": "16.90", "raw_artifacts": [[":uninstall", {":pkgutil": ["com.microsoft.pkg.licensing", "com.microsoft.package.Microsoft_Excel.app"]}], [":pkg", ["Excel.pkg"]]]},
            "veracrypt": {"desc": "Disk encryption", "names": ["VeraCrypt"], "version": "1.26.29", "conflicts_with_args": {":cask": ["veracrypt-fuse-t"]}, "raw_artifacts": [[":uninstall", {":pkgutil": "com.idrix.pkg.veracrypt"}], [":pkg", ["VeraCrypt_Installer.pkg"]]]},
            "veracrypt-fuse-t": {"desc": "Disk encryption on FUSE-T", "names": ["VeraCrypt Fuse-T"], "version": "1.26.29", "conflicts_with_args": {":cask": ["veracrypt"]}, "raw_artifacts": [[":uninstall", {":pkgutil": "com.idrix.pkg.veracrypt"}], [":pkg", ["VeraCrypt_Installer.pkg"]]]}
        }
    });
    serde_json::json!({"payload": payload.to_string(), "signatures": []}).to_string()
}

const IDENTITY: &str = "git -C /repo -c rebase.autoStash=false -c core.quotePath=false -c user.useConfigOnly=true var GIT_COMMITTER_IDENT";

#[test]
fn doctor_asks_the_repo_for_name_and_email() {
    use heimr::doctor::checks;
    let note = |sys: &heimr::fake::FakeSystem| {
        let (ctx, _) = load(sys);
        checks(&ctx)
            .unwrap()
            .iter()
            .map(|f| f.full())
            .any(|t| t.contains("Git has no user.name or user.email for /repo"))
    };
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    sys.set_output("git config user.name", 0, "Me\n");
    sys.set_output(IDENTITY, 128, "");
    assert!(note(&sys), "a name without an email is not enough");
    sys.set_output(IDENTITY, 0, "Me <me@example.org> 1 +0000\n");
    assert!(!note(&sys));
}

#[test]
fn doctor_findings() {
    use heimr::doctor::{checks, Level};
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[settings]\naccount = \"me\"\n\n[packages]\ncasks = [\"wireshark-app\", \"element\"]\nappstore = [{ name = \"Keynote\", id = 1 }]\n");
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys.set_output(
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output("brew info --json=v2 --installed", 0, r#"{"formulae":[{"name":"wireshark","full_name":"wireshark","installed":[{"installed_on_request":true}]}],"casks":[{"token":"stats","full_token":"stats"},{"token":"mullvad-vpn","full_token":"mullvad-vpn"},{"token":"mactex","full_token":"mactex"}]}"#);
    sys.set_output("id -un", 0, "someone\n");
    sys.set_output(IDENTITY, 0, "Me <me@example.org> 1 +0000\n");
    for d in [
        "/Applications/Stats.app",
        "/Applications/Messenger/Element.app",
        "/Applications/Foo.app",
        "/Applications/Keynote.app/Contents/_MASReceipt",
        "/Applications/Mullvad VPN.app",
        "/Applications/ntfy.app/Wrapper",
        "/Applications/TeX/TeXShop.app",
    ] {
        sys.add_dir(Path::new(d));
    }
    let (ctx, _) = load(&sys);
    let findings = checks(&ctx).unwrap();
    let texts: Vec<String> = findings.iter().map(|f| f.full()).collect();
    let problems: Vec<String> = findings
        .iter()
        .filter(|f| f.level == Level::Problem)
        .map(|f| f.full())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.starts_with("Command Line Tools are installed")),
        "{texts:?}"
    );
    assert!(
        problems
            .iter()
            .any(|t| t.contains("cannot write into /Applications/Stats.app")),
        "App Management: {problems:?}"
    );
    assert!(
        problems.iter().any(|t| t.contains(
            "Formula wireshark and cask wireshark-app install the same commands (tshark, dumpcap)"
        )),
        "{problems:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains(
            "/Applications/Messenger/Element.app is installed by hand and listed in the repo"
        ) && t.contains("appdir = \"/Applications/Messenger\"")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("no matching cask") && t.contains("Foo")),
        "{texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("Keynote.app")),
        "App Store apps are managed: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("Stats.app is not managed")),
        "installed casks are managed: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("Mullvad VPN.app")),
        "pkg casks name their app without .app: {texts:?}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("TeXShop.app")),
        "apps under a folder an installed cask owns are managed: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("iPad app") && t.contains("ntfy")),
        "{texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("cannot write into /Applications/Stats.app")),
        "the probe is a Homebrew app: {texts:?}"
    );
    assert!(
        texts
            .iter()
            .any(|t| t.contains("The account is someone, but the repo expects me")),
        "{texts:?}"
    );
    assert!(
        texts.iter().any(|t| t.contains("mas is not on PATH")),
        "{texts:?}"
    );
}

#[test]
fn bootstrap_skips_what_exists() {
    let sys = bootstrapped_mac();
    let options = BootstrapOptions::default().yes(true);
    let code = heimr::bootstrap::run(&sys, Some("forge"), options).unwrap();
    assert_eq!(code, 0);
    assert!(!sys.called("xcode-select --install"));
    assert!(
        !sys.called("/bin/bash -c NONINTERACTIVE"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zprofile")).unwrap(),
        "export A=1\neval \"$(/opt/homebrew/bin/brew shellenv)\"\n"
    );
    assert!(
        sys.called("ssh-keygen -t ed25519 -f /Users/test/.ssh/forge"),
        "{:?}",
        sys.calls()
    );
    let sys = FakeSystem::new("TestMac");
    sys.set_output("xcode-select -p", 0, "/x\n");
    assert!(heimr::bootstrap::run(&sys, None, BootstrapOptions::default()).is_err());
}

#[test]
fn an_app_installed_by_hand_is_offered_captured_with_its_folder_and_taken_over() {
    use heimr::commands;
    use heimr::model::{Status, Val};
    let config = "[machine.TestMac]\n\n[manage]\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[packages]\ncasks = [\"stats\"]\n";
    let sys = setup_as("TestMac", config);
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"stats","full_token":"stats"}]}"#,
    );
    for d in [
        "/Applications/Stats.app",
        "/Applications/Messenger/Element.app",
        "/Applications/TeXShop.app",
    ] {
        sys.add_dir(Path::new(d));
    }
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let find = |rows: &[commands::Row], id: &str| {
        rows.iter()
            .find(|r| r.entry.id == id)
            .map(|r| (r.status, r.entry.mac.clone()))
    };
    assert_eq!(
        find(&rows, "cask/element"),
        Some((
            Status::Unmanaged,
            Some(Val::Manual(Some("/Applications/Messenger".into())))
        ))
    );
    assert_eq!(
        find(&rows, "cask/texshop"),
        Some((Status::Unmanaged, Some(Val::Manual(None))))
    );
    assert_eq!(
        find(&rows, "cask/stats").map(|(s, _)| s),
        Some(Status::InSync),
        "a cask Homebrew installed is not by hand"
    );
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        CaptureOptions::default().yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains(r#"{ name = "element", appdir = "/Applications/Messenger" }"#),
        "{text}"
    );
    assert!(!text.contains("texshop"), "only the chosen one: {text}");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert_eq!(
        find(&rows, "cask/element").map(|(s, _)| s),
        Some(Status::Apply),
        "listed now; apply lets Homebrew take the copy over"
    );
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert_eq!(
        code, 1,
        "the terminal may not change the app, so nothing is adopted"
    );
    assert!(!sys.called(bundle), "{:?}", sys.calls());
    sys.set_output("test -w /Applications/Messenger/Element.app", 0, "");
    sys.set_output(bundle, 0, "");
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(bundle), "{:?}", sys.calls());
    let brewfile = sys.removed_text(Path::new("/tmp/heimr-Brewfile")).unwrap();
    assert!(
        brewfile.contains(r#"cask "element", args: { appdir: "/Applications/Messenger" }"#),
        "{brewfile}"
    );
}

#[test]
fn a_folder_under_home_is_written_with_a_tilde_and_expanded_for_homebrew() {
    use heimr::areas::packages::{appdir_path, brewfile};
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[packages]\ncasks = [{ name = \"element\", appdir = \"~/Applications\" }]\n");
    let (ctx, _) = load(&sys);
    assert_eq!(
        appdir_path(Path::new("/Users/test"), "~/Applications"),
        "/Users/test/Applications"
    );
    let text = brewfile(&ctx.desired, &ctx.home, None);
    assert!(
        text.contains(r#"cask "element", args: { appdir: "/Users/test/Applications" }"#),
        "{text}"
    );
}

fn by_hand_mac(config: &str, apps: &[&str]) -> FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.add_file(
        Path::new("/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json"),
        index_json().as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    for a in apps {
        sys.add_dir(Path::new(a));
    }
    sys
}

fn info_plist(key: &str, value: &str) -> Vec<u8> {
    xml(&dict(&[(key, s(value))]))
}

#[test]
fn capture_moves_a_listed_cask_to_the_folder_the_app_is_in_and_apply_never_makes_a_second_copy() {
    use heimr::commands;
    use heimr::model::Status;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"element\"]\n"),
        &["/Applications/Messenger/Element.app"],
    );
    let bundle = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";
    sys.set_output(bundle, 0, "");
    sys.set_output("test -w /Applications/Messenger/Element.app", 0, "");
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 1);
    assert!(
        !sys.called(bundle),
        "the entry installs into /Applications while the app is in Messenger: {:?}",
        sys.calls()
    );
    commands::capture_to(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        CaptureOptions::default().all(true).yes(true),
    )
    .unwrap();
    let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
    assert!(
        text.contains(r#"casks = [{ name = "element", appdir = "/Applications/Messenger" }]"#),
        "the listed entry takes the folder: {text}"
    );
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/element")).unwrap();
    assert_eq!(rows[0].status, Status::Apply);
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().yes(true),
    )
    .unwrap();
    assert!(sys.called(bundle), "{:?}", sys.calls());
}

#[test]
fn adding_an_app_that_is_installed_by_hand_leads_to_apply_not_to_a_conflict() {
    use heimr::commands;
    use heimr::model::Status;
    let sys = by_hand_mac(ONLY_PACKAGES, &["/Applications/TeXShop.app"]);
    let (ctx, mut state) = load(&sys);
    heimr::search::add(&ctx, &mut state, "texshop", AddOptions::default(), "shared").unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/texshop")).unwrap();
    assert_eq!(rows[0].status, Status::Apply, "{:?}", rows[0].entry);
}

#[test]
fn doctor_keeps_ignored_apps_apart() {
    use heimr::doctor::checks;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\nignore = [\"texshop\"]\n"),
        &["/Applications/TeXShop.app"],
    );
    let (ctx, _) = load(&sys);
    let texts: Vec<String> = checks(&ctx).unwrap().iter().map(|f| f.full()).collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("as listed in [packages] ignore") && t.contains("TeXShop")),
        "{texts:?}"
    );
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("capture packages cask/texshop")),
        "{texts:?}"
    );
}

#[test]
fn adding_an_app_that_toolbox_manages_is_not_by_hand() {
    use heimr::commands;
    use heimr::model::Status;
    let sys = by_hand_mac(ONLY_PACKAGES, &[]);
    sys.add_dir(Path::new(
        "/Users/test/Library/Application Support/JetBrains/Toolbox",
    ));
    sys.add_file(
        Path::new("/Users/test/Applications/PyCharm.app/Contents/Info.plist"),
        &info_plist("CFBundleIdentifier", "com.jetbrains.pycharm"),
    );
    let (ctx, mut state) = load(&sys);
    heimr::search::add(&ctx, &mut state, "pycharm", AddOptions::default(), "shared").unwrap();
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/pycharm")).unwrap();
    assert_eq!(rows[0].status, Status::Apply, "{:?}", rows[0].entry);
}

#[test]
fn a_folder_with_a_trailing_slash_is_the_same_folder() {
    use heimr::areas::packages::appdir_path;
    let home = Path::new("/Users/test");
    assert_eq!(appdir_path(home, "/Applications/TeX/"), "/Applications/TeX");
    assert_eq!(
        appdir_path(home, "~/Applications/"),
        "/Users/test/Applications"
    );
    assert_eq!(appdir_path(home, "/"), "/");
}

#[test]
fn an_app_from_an_installed_pkg_cask_is_not_offered_again() {
    use heimr::commands;
    let sys = by_hand_mac(ONLY_PACKAGES, &["/Applications/VeraCrypt.app"]);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"veracrypt-fuse-t","full_token":"veracrypt-fuse-t"}]}"#,
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows.iter().any(|r| r.entry.id == "cask/veracrypt"),
        "VeraCrypt.app comes from veracrypt-fuse-t: {:?}",
        rows.iter().map(|r| &r.entry.id).collect::<Vec<_>>()
    );
    let texts: Vec<String> = heimr::doctor::checks(&ctx)
        .unwrap()
        .iter()
        .map(|f| f.full())
        .collect();
    assert!(
        !texts.iter().any(|t| t.contains("cask/veracrypt")),
        "{texts:?}"
    );
}

#[test]
fn check_finds_casks_that_exclude_each_other() {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"veracrypt\", \"veracrypt-fuse-t\"]\n"),
        &[],
    );
    let (ctx, _) = load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("veracrypt and veracrypt-fuse-t exclude each other")),
        "{problems:?}"
    );
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"veracrypt-fuse-t\"]\n"),
        &[],
    );
    let (ctx, _) = load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        !problems.iter().any(|p| p.contains("exclude")),
        "{problems:?}"
    );
}

#[test]
fn versions_compare_the_way_homebrew_names_them() {
    use heimr::areas::packages::same_version;
    assert!(same_version("2.9.6", "2.9.6"));
    assert!(same_version("PrusaSlicer-2.9.6", "2.9.6"));
    assert!(!same_version("3.1.1", "3.1.2"));
    assert!(!same_version("1.2.30", "1.2.3"));
    assert!(!same_version("5.10.2", "5.13.0"));
    assert!(same_version("v1.2.3", "1.2.3"));
    assert!(same_version("1.2", "1.2.0"));
    assert!(same_version("1.2.0", "1.2"));
    assert!(same_version("Version 4.7.5 (123)", "4.7.5"));
}

#[test]
fn a_package_id_two_products_share_does_not_hide_an_app() {
    use heimr::commands;
    let sys = by_hand_mac(ONLY_PACKAGES, &["/Applications/Microsoft Word.app"]);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"excel","full_token":"excel"}]}"#,
    );
    sys.set_output(
        "pkgutil --file-info /Applications/Microsoft Word.app",
        0,
        "volume: /\npath: /Applications/Microsoft Word.app\n\npkgid: com.microsoft.package.Microsoft_Word.app\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        rows.iter().any(|r| r.entry.id == "cask/word"),
        "Word came by hand, only the licensing package is shared: {:?}",
        rows.iter().map(|r| &r.entry.id).collect::<Vec<_>>()
    );
    sys.set_output(
        "pkgutil --file-info /Applications/Microsoft Word.app",
        0,
        "pkgid: com.microsoft.package.Microsoft_Excel.app\n",
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !rows.iter().any(|r| r.entry.id == "cask/word"),
        "a receipt from an installed cask's own package means Homebrew put it there"
    );
}

#[test]
fn check_names_every_mac_that_gets_both() {
    let sys = by_hand_mac(
        "[machine.TestMac]\n\n[machine.Other]\n\n[packages]\ncasks = [\"veracrypt\", \"veracrypt-fuse-t\"]\n",
        &[],
    );
    let (ctx, _) = load(&sys);
    let problems = heimr::commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("Other, TestMac get both")),
        "{problems:?}"
    );
}

const BUNDLE: &str = "brew bundle install --no-upgrade --verbose --file /tmp/heimr-Brewfile";

fn pinta_mac(installed: &str) -> FakeSystem {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"pinta\"]\n"),
        &["/Applications/Pinta.app"],
    );
    sys.add_file(
        Path::new("/Applications/Pinta.app/Contents/Info.plist"),
        &info_plist("CFBundleShortVersionString", installed),
    );
    sys.set_output("test -w /Applications/Pinta.app", 0, "");
    sys
}

fn downloaded(sys: &FakeSystem, tok: &str) {
    let path = format!("/Users/test/Library/Caches/Homebrew/downloads/abc--{tok}.dmg");
    sys.set_output(
        &format!("brew --cache --cask {tok}"),
        0,
        format!("{path}\n"),
    );
    sys.add_file(Path::new(&path), b"dmg");
}

fn bundles(sys: &FakeSystem) -> usize {
    sys.calls().iter().filter(|c| c.as_str() == BUNDLE).count()
}

#[test]
fn a_refused_takeover_is_replaced_only_when_asked() {
    use heimr::commands;
    use heimr::system::System;
    let sys = pinta_mac("3.1.1");
    downloaded(&sys, "pinta");
    sys.set_output_sequence(BUNDLE, &[1]);
    let (ctx, mut state) = load(&sys);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 1);
    assert_eq!(
        bundles(&sys),
        1,
        "Homebrew decides about the takeover itself"
    );
    assert!(!sys.called("/usr/bin/trash -s /Applications/Pinta.app"));
    assert!(sys.exists(Path::new("/Applications/Pinta.app")));
    sys.set_output_sequence(BUNDLE, &[1, 0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.called("/usr/bin/trash -s /Applications/Pinta.app"),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.exists(Path::new("/Applications/Pinta.app")));
    assert_eq!(
        bundles(&sys),
        3,
        "refused once more, then installed after the copy left"
    );
}

#[test]
fn without_the_download_in_the_cache_nothing_is_replaced() {
    use heimr::commands;
    use heimr::system::System;
    let sys = pinta_mac("3.1.1");
    sys.set_output_sequence(BUNDLE, &[1]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        !sys.called("/usr/bin/trash -s /Applications/Pinta.app"),
        "a failed download must not cost the app: {:?}",
        sys.calls()
    );
    assert!(sys.exists(Path::new("/Applications/Pinta.app")));
}

#[test]
fn a_takeover_homebrew_accepts_replaces_nothing() {
    use heimr::commands;
    let sys = pinta_mac("3.1.2");
    downloaded(&sys, "pinta");
    sys.set_output_sequence(BUNDLE, &[0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        !sys.called("/usr/bin/trash -s /Applications/Pinta.app"),
        "{:?}",
        sys.calls()
    );
    assert_eq!(bundles(&sys), 1);
}

#[test]
fn every_app_of_a_cask_is_replaced_together() {
    use heimr::commands;
    use heimr::system::System;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"duo\"]\n"),
        &["/Applications/Duo.app", "/Applications/Duo Helper.app"],
    );
    sys.set_output("test -w /Applications/Duo.app", 0, "");
    sys.set_output("test -w /Applications/Duo Helper.app", 0, "");
    downloaded(&sys, "duo");
    sys.set_output_sequence(BUNDLE, &[1, 0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/duo"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        !sys.exists(Path::new("/Applications/Duo.app")),
        "{:?}",
        sys.calls()
    );
    assert!(!sys.exists(Path::new("/Applications/Duo Helper.app")));
    assert_eq!(bundles(&sys), 2);
}

#[test]
fn a_copy_in_another_folder_is_never_installed_twice() {
    use heimr::commands;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"prusa\"]\n"),
        &["/Applications/Original Prusa Drivers/PrusaSlicer.app"],
    );
    sys.set_output_sequence(BUNDLE, &[0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/prusa"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 1);
    assert_eq!(bundles(&sys), 0, "{:?}", sys.calls());
    assert!(!sys.calls().iter().any(|c| c.starts_with("/usr/bin/trash")));
}

#[test]
fn replacing_moves_the_copy_aside_and_trashes_it_only_after_the_install() {
    use heimr::commands;
    let sys = pinta_mac("3.1.1");
    downloaded(&sys, "pinta");
    sys.set_output_sequence(BUNDLE, &[1, 0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    let calls = sys.calls();
    let aside = calls
        .iter()
        .position(|c| c == "rename /Applications/Pinta.app /Applications/Pinta.app.heimr-old")
        .expect("moved aside");
    let second = calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.as_str() == BUNDLE)
        .map(|(i, _)| i)
        .nth(1)
        .expect("installed again");
    let trash = calls
        .iter()
        .position(|c| c == "/usr/bin/trash -s /Applications/Pinta.app.heimr-old")
        .expect("old copy to the Trash");
    assert!(aside < second && second < trash, "{calls:?}");
}

#[test]
fn a_failed_install_puts_the_old_copy_back() {
    use heimr::commands;
    use heimr::system::System;
    let sys = pinta_mac("3.1.1");
    downloaded(&sys, "pinta");
    sys.set_output_sequence(BUNDLE, &[1, 1]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/pinta"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert!(
        sys.calls()
            .iter()
            .any(|c| c == "rename /Applications/Pinta.app.heimr-old /Applications/Pinta.app"),
        "{:?}",
        sys.calls()
    );
    assert!(sys.exists(Path::new("/Applications/Pinta.app/Contents/Info.plist")));
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("/usr/bin/trash")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn an_app_another_installed_cask_owns_is_left_alone() {
    use heimr::commands;
    use heimr::system::System;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"accordance\"]\n"),
        &["/Applications/Accordance.app"],
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"accordance@13","full_token":"accordance@13"}]}"#,
    );
    sys.set_output("test -w /Applications/Accordance.app", 0, "");
    downloaded(&sys, "accordance");
    sys.set_output_sequence(BUNDLE, &[1, 0]);
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/accordance"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(bundles(&sys), 0, "{:?}", sys.calls());
    assert!(!sys
        .calls()
        .iter()
        .any(|c| c.starts_with("rename") || c.starts_with("/usr/bin/trash")));
    assert!(sys.exists(Path::new("/Applications/Accordance.app")));
}

#[test]
fn an_app_in_a_different_folder_from_its_entry_says_so_instead_of_promising_a_takeover() {
    use heimr::commands;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"element\"]\n"),
        &["/Applications/Messenger/Element.app"],
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/element")).unwrap();
    let note = rows[0].entry.note.clone().unwrap_or_default();
    assert!(note.contains("records its folder first"), "{note}");
}

#[test]
fn misplaced_by_hand_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"element\"]\n"),
        &["/Applications/Messenger/Element.app"],
    );
    let (ctx, mut state) = load(&sys);
    heimr::commands::status(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        heimr::commands::StatusOptions::default(),
    )
    .unwrap();
}

#[test]
fn status_promises_no_takeover_for_an_app_in_another_folder() {
    let out = crate::support::printed!("misplaced_by_hand_scenario");
    let line = out
        .lines()
        .find(|l| l.contains("element"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("installed by hand"), "{out}");
    assert!(!line.contains("Homebrew take it over"), "{out}");
}

#[test]
fn a_target_on_the_next_line_is_read_like_one_on_the_same_line() {
    let one = parse_cask(
        "cask \"telegram-desktop\" do\n  version \"1\"\n  app \"Telegram.app\", target: \"Telegram Desktop.app\"\nend\n",
    );
    let two = parse_cask(
        "cask \"telegram-desktop\" do\n  version \"1\"\n  app \"Telegram.app\",\n      target: \"Telegram Desktop.app\"\nend\n",
    );
    assert_eq!(two.apps, one.apps);
}

#[test]
fn an_explicit_tap_url_is_not_trusted_on_its_own() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://evil.example/taps.git\"\n",
    );
    let (ctx, _) = load(&sys);
    let tap = ctx
        .desired
        .taps
        .iter()
        .find(|t| t.name == "me/mac")
        .unwrap();
    assert!(!tap.trusted);
    let line = heimr::areas::packages::brewfile_line(
        &ctx.desired,
        &ctx.home,
        heimr::areas::packages::PackageKind::Tap,
        "me/mac",
    )
    .unwrap();
    assert!(!line.contains("trusted"), "{line}");
    let sys = setup_as("Air", "[machine.Air]\n\n[tap]\nname = \"me/mac\"\n");
    sys.set_output(
        "git -C /repo remote get-url origin",
        0,
        "ssh://forge/me/mac-config.git\n",
    );
    let (ctx, _) = load(&sys);
    assert!(
        ctx.desired
            .taps
            .iter()
            .find(|t| t.name == "me/mac")
            .unwrap()
            .trusted
    );
}

#[test]
fn pinning_refuses_architecture_specific_casks_and_replaces_livecheck() {
    let arch = "cask \"ex\" do\n  on_arm do\n    version \"1\"\n  end\nend\n";
    assert!(pin_text(arch, "ex", "ex@1", "1.0", None).is_err());
    let plain = "cask \"ex\" do\n  version \"2.0\"\n  sha256 \"aaa\"\n\n  url \"https://x/#{version}.zip\"\n  homepage \"https://x\"\n\n  livecheck do\n    url :url\n    strategy :page_match do |page|\n      page\n    end\n  end\n\n  app \"Ex.app\"\nend\n";
    let out = pin_text(plain, "ex", "ex@1", "1.0", Some("bbb")).unwrap();
    assert!(
        out.contains("livecheck do\n    skip \"pinned to 1.0\"\n  end"),
        "{out}"
    );
    assert!(!out.contains("page_match"), "{out}");
    assert_eq!(out.matches("livecheck do").count(), 1, "{out}");
    assert!(out.contains("version \"1.0\""), "{out}");
    assert!(out.contains("sha256 \"bbb\""), "{out}");
    assert!(out.contains("app \"Ex.app\""), "{out}");
}

#[test]
fn a_machine_layer_can_give_a_shared_cask_its_own_folder() {
    let cfg = heimr::config::Config::parse(
        "[machine.Air.packages]\ncasks = [{ name = \"element\", appdir = \"/Applications/Chat\" }]\n\n[packages]\ncasks = [\"element\"]\n",
    )
    .unwrap();
    let d = cfg.desired_for("Air").unwrap();
    let el = d.casks.iter().find(|c| c.name == "element").unwrap();
    assert_eq!(
        el.appdir.as_deref(),
        Some("/Applications/Chat"),
        "the machine layer's appdir is dropped: {:?}",
        d.casks
    );
}

#[test]
fn a_machine_layer_can_give_a_shared_tap_its_own_url() {
    let cfg = heimr::config::Config::parse(
        "[machine.Air.packages]\ntaps = [{ name = \"me/tools\", url = \"ssh://git.example.invalid/me/tools.git\" }]\n\n[packages]\ntaps = [\"me/tools\"]\n",
    )
    .unwrap();
    let d = cfg.desired_for("Air").unwrap();
    let t = d.taps.iter().find(|t| t.name == "me/tools").unwrap();
    assert!(
        t.url.is_some(),
        "the machine layer's url is dropped: {:?}",
        d.taps
    );
}

#[test]
fn a_plain_name_in_a_higher_layer_keeps_the_folder_from_below() {
    let cfg = heimr::config::Config::parse(
        "[machine.Air.packages]\ncasks = [\"element\"]\n\n[packages]\ncasks = [{ name = \"element\", appdir = \"/Applications/Chat\" }]\n",
    )
    .unwrap();
    let d = cfg.desired_for("Air").unwrap();
    let el = d.casks.iter().find(|c| c.name == "element").unwrap();
    assert_eq!(el.appdir.as_deref(), Some("/Applications/Chat"));
}

fn bootstrapped_mac() -> FakeSystem {
    let sys = FakeSystem::new("TestMac");
    sys.set_output(
        "xcode-select -p",
        0,
        "/Library/Developer/CommandLineTools\n",
    );
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"#!/bin/bash\n");
    sys.add_file(Path::new("/Users/test/.zprofile"), b"export A=1\n");
    sys.set_output(
        "ssh-keygen -t ed25519 -f /Users/test/.ssh/forge -N  -C TestMac",
        0,
        "",
    );
    sys
}

#[test]
fn bootstrap_without_a_terminal_leaves_zprofile_alone() {
    let sys = bootstrapped_mac();
    let code = heimr::bootstrap::run(&sys, None, BootstrapOptions::default()).unwrap();
    assert_eq!(code, 0);
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zprofile")).unwrap(),
        "export A=1\n"
    );
}

#[test]
fn bootstrap_key_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = bootstrapped_mac();
    heimr::bootstrap::run(&sys, Some("forge"), BootstrapOptions::default()).unwrap();
}

#[test]
fn bootstrap_says_what_it_left_and_that_the_key_has_no_passphrase() {
    let out = crate::support::printed!("bootstrap_key_scenario");
    assert!(out.contains("heimr bootstrap --yes adds eval"), "{out}");
    assert!(
        out.contains("created ~/.ssh/forge, without a passphrase"),
        "{out}"
    );
    assert!(out.contains("ssh-keygen -p -f ~/.ssh/forge"), "{out}");
    assert!(
        out.contains("~/.zprofile does not do it for new ones"),
        "{out}"
    );
}

#[test]
fn doctor_says_what_apply_installs_for_a_missing_tool() {
    let sys = by_hand_mac(
        &format!(
            "{ONLY_PACKAGES}[packages]\nformulae = [\"uv\"]\ncargo = [\"bat\"]\nuv = [\"ruff\"]\n"
        ),
        &[],
    );
    let (ctx, _) = load(&sys);
    let texts: Vec<String> = heimr::doctor::checks(&ctx)
        .unwrap()
        .iter()
        .map(|f| f.full())
        .collect();
    let cargo = texts
        .iter()
        .find(|t| t.contains("cargo is not on PATH"))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert!(
        cargo.contains("Homebrew installs rust by itself during heimr apply"),
        "{cargo}"
    );
    assert!(cargo.contains("heimr prune keeps it"), "{cargo}");
    assert!(cargo.contains("heimr add rust"), "{cargo}");
    let uv = texts
        .iter()
        .find(|t| t.contains("uv is not on PATH"))
        .unwrap_or_else(|| panic!("{texts:?}"));
    assert!(uv.contains("the repo lists uv, which brings it"), "{uv}");
    assert!(!uv.contains("heimr add uv"), "{uv}");
    assert!(
        !texts.iter().any(|t| t.contains("has no index")),
        "{texts:?}"
    );
}

#[test]
fn doctor_and_add_name_brew_update_when_the_index_is_missing() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    sys.set_output("brew --version", 0, "Homebrew 7.0.2\n");
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    let (ctx, mut state) = load(&sys);
    let texts: Vec<String> = heimr::doctor::checks(&ctx)
        .unwrap()
        .iter()
        .map(|f| f.full())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t.contains("Homebrew has no index on this Mac yet")
                && t.contains("brew update")),
        "{texts:?}"
    );
    let err = heimr::search::add(
        &ctx,
        &mut state,
        "ripgrep",
        heimr::search::AddOptions::default(),
        "shared",
    )
    .unwrap_err();
    assert!(
        err.to_string()
            .contains("`brew update` fetches the index, or pass --type"),
        "{err}"
    );
}

#[test]
fn cask_pin_warnings_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[packages]\ncasks = [\"nova\"]\n",
    );
    let latest = OFFICIAL.replace(
        "https://panic.com/download/nova/Nova%20#{version}.zip",
        "https://panic.com/download/nova/latest.zip",
    );
    assert_ne!(latest, OFFICIAL);
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        latest.as_bytes(),
    );
    sys.set_download("https://panic.com/download/nova/latest.zip", b"ZIPDATA");
    let (ctx, mut state) = load(&sys);
    heimr::casks::pin(&ctx, &mut state, Pin::new("nova", "12.4"), "shared").unwrap();
}

#[test]
fn cask_pin_names_a_download_without_version_and_the_official_cask_still_listed() {
    let out = crate::support::printed!("cask_pin_warnings_scenario");
    assert!(
        out.contains("the download address of nova does not contain the version"),
        "{out}"
    );
    assert!(
        out.contains("shared still lists the official nova cask"),
        "{out}"
    );
    assert!(out.contains("heimr remove nova --type cask"), "{out}");
}

const TOOLS_WINDOW: &str = "pgrep -x Install Command Line Developer Tools";
const TOOLS_TO_FRONT: &str = "open -b com.apple.dt.CommandLineTools.installondemand";

#[test]
fn a_closed_command_line_tools_window_ends_the_wait() {
    let sys = FakeSystem::new("TestMac");
    sys.set_output("xcode-select -p", 2, "");
    sys.set_output(TOOLS_TO_FRONT, 0, "");
    sys.set_output_sequence(TOOLS_WINDOW, &[1, 0, 0, 0, 1]);
    assert!(heimr::bootstrap::installer_closed(&sys, 0));
    let shown = sys.calls().iter().filter(|c| *c == TOOLS_TO_FRONT).count();
    assert_eq!(shown, 2, "{:?}", sys.calls());
}

#[test]
fn finished_command_line_tools_end_the_wait_without_a_complaint() {
    let sys = FakeSystem::new("TestMac");
    sys.set_output_sequence("xcode-select -p", &[2, 2, 0]);
    sys.set_output(TOOLS_TO_FRONT, 0, "");
    sys.set_output_sequence(TOOLS_WINDOW, &[0, 1]);
    assert!(!heimr::bootstrap::installer_closed(&sys, 0));
}

#[test]
fn bootstrap_accepts_the_line_homebrew_itself_suggests() {
    let zprofile = Path::new("/Users/test/.zprofile");
    let suggested = "\neval \"$(/opt/homebrew/bin/brew shellenv zsh)\"\n";
    let sys = bootstrapped_mac();
    sys.add_file(zprofile, suggested.as_bytes());
    heimr::bootstrap::run(&sys, None, BootstrapOptions::default().yes(true)).unwrap();
    assert_eq!(sys.file_text(zprofile).unwrap(), suggested);
    let sys = bootstrapped_mac();
    let off = "# eval \"$(/opt/homebrew/bin/brew shellenv zsh)\"\n";
    sys.add_file(zprofile, off.as_bytes());
    heimr::bootstrap::run(&sys, None, BootstrapOptions::default().yes(true)).unwrap();
    assert_eq!(
        sys.file_text(zprofile).unwrap(),
        format!("{off}eval \"$(/opt/homebrew/bin/brew shellenv)\"\n")
    );
}

const TRUST: &str = "brew trust --json=v1";

const FOREIGN: &str = "taps = [{ name = \"third/x\", url = \"https://git.example/third/x\" }]\ncasks = [\"third/x/fine\", \"stats\"]\n";

fn trust_mac(packages: &str, trusted: &str) -> FakeSystem {
    let sys = setup_as("TestMac", &format!("{ONLY_PACKAGES}{packages}"));
    sys.set_output(
        "git -C /repo remote get-url origin",
        0,
        "ssh://git@git.example/me/conf.git\n",
    );
    if packages.contains("[tap]") {
        sys.add_file(Path::new("/repo/Casks/fine.rb"), b"cask");
    }
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output("brew tap", 0, "");
    sys.set_output(BUNDLE, 0, "");
    sys.set_output(TRUST, 0, trusted);
    sys
}

fn apply_packages(sys: &FakeSystem) -> (i32, String) {
    let (ctx, mut state) = load(sys);
    let options = ApplyOptions::default().all(true).yes(true);
    let code = heimr::commands::apply(&ctx, &mut state, Some("packages"), None, options).unwrap();
    let files = sys.removed_texts(Path::new("/tmp/heimr-Brewfile"));
    (code, files.join("--\n"))
}

#[test]
fn a_cask_from_a_tap_nobody_trusts_here_is_not_handed_to_homebrew() {
    let packages = format!("[packages]\n{FOREIGN}");
    for trusted in [
        "{}",
        r#"{"taps":["third/x"],"formulae":["third/x/fine"],"casks":["third/x/other"]}"#,
        r#"{"taps":["https://git.example/third/y"],"casks":["https://git.example/third/y/fine"]}"#,
    ] {
        let sys = trust_mac(&packages, trusted);
        let (code, brewfile) = apply_packages(&sys);
        assert_eq!(code, 1, "{trusted}");
        assert!(brewfile.contains("cask \"stats\""), "{brewfile}");
        assert!(!brewfile.contains("third/x/fine"), "{trusted}: {brewfile}");
        assert!(
            brewfile.contains("tap \"third/x\", \"https://git.example/third/x\""),
            "{brewfile}"
        );
    }
    let sys = trust_mac(&packages, "{}");
    sys.set_output_full(TRUST, 1, "", "Error: trust.json is writable by others\n");
    assert!(!apply_packages(&sys).1.contains("third/x/fine"));
}

#[test]
fn a_cask_goes_to_homebrew_once_it_or_its_tap_is_trusted() {
    let custom = format!("[packages]\n{FOREIGN}");
    let usual = "[packages]\ntaps = [\"third/x\"]\ncasks = [\"third/x/fine\", \"stats\"]\n";
    let official = "[packages]\ntaps = [\"homebrew/x\"]\ncasks = [\"homebrew/x/fine\"]\n";
    let own = "[tap]\nname = \"me/mac\"\n\n[packages]\ncasks = [\"me/mac/fine\"]\n";
    for (packages, trusted) in [
        (custom.as_str(), r#"{"casks":["third/x/fine"]}"#),
        (&custom, r#"{"taps":["https://git.example/third/x"]}"#),
        (&custom, r#"{"casks":["https://git.example/third/x/fine"]}"#),
        (usual, r#"{"taps":["third/x"]}"#),
        (usual, r#"{"casks":["third/x/fine"]}"#),
        (official, "{}"),
        (own, "{}"),
    ] {
        let sys = trust_mac(packages, trusted);
        let (_, brewfile) = apply_packages(&sys);
        assert!(brewfile.contains("/fine\""), "{trusted}: {brewfile}");
        assert_eq!(bundles(&sys), 1);
    }
    let sys = trust_mac(&custom, "");
    sys.set_output_full(TRUST, 1, "", "Error: Unknown command: brew trust\n");
    assert!(apply_packages(&sys).1.contains("third/x/fine"));
}

#[test]
fn trust_counts_for_the_remote_homebrew_really_has() {
    let place = "/opt/homebrew/Library/Taps/third/homebrew-x";
    let trusted = r#"{"taps":["third/x"]}"#;
    for (remote, goes) in [
        ("git@github.com:Third/homebrew-x.git", true),
        ("https://git.example/third/x", false),
    ] {
        let list = "[packages]\ntaps = [\"third/x\"]\ncasks = [\"third/x/fine\"]\n";
        let sys = trust_mac(list, trusted);
        sys.set_output("brew tap", 0, "third/x\n");
        sys.set_output("brew --repository", 0, "/opt/homebrew\n");
        sys.add_dir(Path::new(&format!("{place}/.git")));
        let asked = format!("git -C {place} config --get remote.origin.url");
        sys.set_output(&asked, 0, format!("{remote}\n"));
        apply_packages(&sys);
        assert_eq!(bundles(&sys), usize::from(goes), "{remote}");
    }
}

#[test]
fn a_foreign_address_under_a_trusted_name_is_not_trusted() {
    for list in [
        "[packages]\ntaps = [{ name = \"homebrew/x\", url = \"https://git.example/x\" }]\ncasks = [\"homebrew/x/fine\"]\n",
        "[tap]\nname = \"me/mac\"\n\n[packages]\ntaps = [{ name = \"me/homebrew-mac\", url = \"https://git.example/x\" }, \"me/mac\"]\ncasks = [\"me/mac/fine\"]\n",
    ] {
        let sys = trust_mac(list, "{}");
        let (code, brewfile) = apply_packages(&sys);
        assert_eq!(code, 1, "{list}");
        assert!(!brewfile.contains("cask "), "{brewfile}");
    }
}

#[test]
fn untrusted_cask_scenario() {
    if !child() {
        return;
    }
    let sys = trust_mac(&format!("[packages]\n{FOREIGN}"), "{}");
    apply_packages(&sys);
}

#[test]
fn a_cask_from_an_untrusted_tap_gets_the_words_a_formula_gets() {
    let out = printed!("untrusted_cask_scenario");
    assert!(
        out.contains("cask/third/x/fine: Homebrew installs nothing from the tap third/x until you trust it on this Mac; look at what it offers, then run `brew trust --tap third/x` and apply again"),
        "{out}"
    );
    assert!(!out.contains("brew bundle install failed"), "{out}");
}

#[test]
fn upgrade_leaves_a_cask_from_an_untrusted_tap_out() {
    use heimr::commands::{upgrade, UpgradeOptions};
    let fine = r#"{"formulae":[],"casks":[{"token":"fine","full_token":"third/x/fine","installed":"1.0","version":"2.0","outdated":true}]}"#;
    let list = "[packages]\ntaps = [\"third/x\"]\ncasks = [\"third/x/fine\"]\n";
    for (trusted, code) in [("{}", 1), (r#"{"taps":["third/x"]}"#, 1)] {
        let sys = trust_mac(list, trusted);
        sys.set_output("brew info --json=v2 --installed", 0, fine);
        sys.set_output("brew update --quiet", 0, "");
        let (ctx, mut state) = load(&sys);
        let options = UpgradeOptions::default().yes(true);
        let ended = upgrade(&ctx, &mut state, Some("fine"), options).unwrap();
        assert_eq!(ended, code, "{trusted}");
        let ran = sys.called("brew upgrade --cask third/x/fine");
        assert_eq!(ran, trusted != "{}", "{:?}", sys.calls());
    }
}
