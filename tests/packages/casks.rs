use crate::support::{
    child, copy_base, dict, load, printed, rerun, s, setup_as, xml, ONLY_PACKAGES,
};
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
    assert_eq!(
        interpolate(
            "https://x/#{version.no_dots}/#{version.dots_to_underscores}/#{version.dots_to_hyphens}",
            "2.0,3.1"
        )
        .unwrap(),
        "https://x/20,31/2_0,3_1/2-0,3-1",
        "Homebrew changes the dots behind the comma as well"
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
fn a_livecheck_with_a_condition_is_replaced_as_a_whole() {
    let source = OFFICIAL.replace(
        "    strategy :sparkle\n",
        "    strategy :page_match do |page, regex|\n      if page.empty?\n        next\n      else\n        page.scan(regex).map do |m|\n          m[0]\n        end\n      end\n    end\n",
    );
    assert_ne!(source, OFFICIAL);
    let pinned = |text: &str| pin_text(text, "nova", "nova@12", "12.4", None).unwrap();
    assert_eq!(pinned(&source), pinned(OFFICIAL));
}

#[test]
fn a_version_behind_a_condition_in_a_macos_block_is_seen() {
    let source = OFFICIAL.replace(
        "  version \"14.1\"\n",
        "  on_ventura do\n    if Hardware::CPU.arm?\n      depends_on formula: \"jq\"\n    end\n    version \"13.0\"\n  end\n",
    );
    assert_ne!(source, OFFICIAL);
    let err = pin_text(&source, "nova", "nova@12", "12.4", None).unwrap_err();
    assert!(err.to_string().contains("on_ventura"), "{err}");
}

#[test]
fn tap_in_brewfile_and_add_resolves_own_cask() {
    use heimr::areas::packages::brewfile;
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n\n[packages]\ncasks = [\"stats\"]\n",
    );
    sys.add_file(
        Path::new("/repo/Casks/nova@12.rb"),
        pin_text(OFFICIAL, "nova", "nova@12", "12.4", None)
            .unwrap()
            .as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    assert_eq!(ctx.tap, Some(("me/mac".into(), "/repo".into())));
    let bf = brewfile(&ctx.desired, &ctx.home, None);
    assert!(
        bf.starts_with("tap \"me/mac\", \"/repo\", trusted: true\n"),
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
fn pinning_an_installed_cask_again_keeps_it_known_as_installed() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n\n[packages]\ncasks = [\"me/mac/nova@12\"]\n",
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"nova@12","full_token":"me/mac/nova@12","tap":"me/mac","version":"12.4","installed":"12.4"}]}"#,
    );
    let (ctx, mut state) = load(&sys);
    state.set("packages/cask/me/mac/nova@12", "present".into());
    let pin = Pin::new("nova", "12.5").no_verify(true);
    heimr::casks::pin(&ctx, &mut state, pin, "shared").unwrap();
    assert_eq!(state.get("packages/cask/me/mac/nova@12"), Some("present"));
}

fn pin_nova(tap: &str) {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n{tap}"),
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    let zip = "https://panic.com/download/nova/Nova%2012.4.zip";
    sys.set_download(zip, b"ZIPDATA");
    let (ctx, mut state) = load(&sys);
    heimr::casks::pin(&ctx, &mut state, Pin::new("nova", "12.4"), "shared").unwrap();
    heimr::ui::flush_hints();
}

#[test]
fn pin_with_own_tap_scenario() {
    pin_nova("");
}

#[test]
fn pin_with_other_tap_scenario() {
    pin_nova("url = \"https://example/x.git\"\n");
}

#[test]
fn cask_pin_names_the_way_the_cask_takes_to_the_other_macs() {
    let own = printed!("pin_with_own_tap_scenario");
    assert!(own.contains("heimr sync"), "{own}");
    assert!(!own.contains("brew update"), "{own}");
    let other = printed!("pin_with_other_tap_scenario");
    assert!(other.contains("brew update"), "{other}");
}

fn pin_again(tap: &str, packages: &str, version: &str, to: &str) {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n{tap}\n{packages}"),
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    let old = pin_text(OFFICIAL, "nova", "nova@12", "12.3", None).unwrap();
    sys.add_file(Path::new("/repo/Casks/nova@12.rb"), old.as_bytes());
    let other = old.replace("nova", "tool").replace("Nova", "Tool");
    sys.add_file(Path::new("/repo/Casks/tool@1.rb"), other.as_bytes());
    sys.set_output("brew list --cask nova", 1, "");
    sys.set_output("brew list --cask nova@12", 0, "/opt/x\n");
    let (ctx, mut state) = load(&sys);
    let pin = Pin::new("nova", version).no_verify(true);
    heimr::casks::pin(&ctx, &mut state, pin, to).unwrap();
    heimr::ui::flush_hints();
}

fn pin_beside_a_base(packages: &str) {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        &format!("[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n\n{packages}"),
    );
    copy_base(&sys, "[packages]\ncasks = [\"nova\"]\n");
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    sys.set_output("brew list --cask nova", 1, "");
    let (ctx, mut state) = load(&sys);
    let pin = Pin::new("nova", "12.4").no_verify(true);
    heimr::casks::pin(&ctx, &mut state, pin, "shared").unwrap();
    heimr::ui::flush_hints();
}

#[test]
fn pin_what_the_base_lists_scenario() {
    pin_beside_a_base("");
}

#[test]
fn pin_what_is_left_out_scenario() {
    pin_beside_a_base("[packages]\ncasks = [\"-nova\"]\n");
}

#[test]
fn pin_what_one_mac_still_gets_scenario() {
    pin_beside_a_base(
        "[packages]\ncasks = [\"-nova\"]\n\n[machine.Mini.packages]\ncasks = [\"nova\"]\n",
    );
}

#[test]
fn a_pin_warns_about_the_official_cask_only_while_a_mac_gets_it() {
    let out = printed!("pin_what_the_base_lists_scenario");
    assert!(out.contains("still lists the official nova"), "{out}");
    let out = printed!("pin_what_one_mac_still_gets_scenario");
    assert!(out.contains("still lists the official nova"), "{out}");
    let out = printed!("pin_what_is_left_out_scenario");
    assert!(out.contains("me/mac/nova@12"), "{out}");
    assert!(!out.contains("still lists the official"), "{out}");
    assert!(!out.contains("heimr remove nova"), "{out}");
}

const TWO_PINS: &str = "[packages]\ncasks = [\"me/mac/nova@12\", \"me/mac/tool@1\"]\n";

#[test]
fn pin_again_with_own_tap_scenario() {
    pin_again("", TWO_PINS, "12.4", "shared");
}

#[test]
fn pin_again_with_other_tap_scenario() {
    pin_again(
        "url = \"https://example/x.git\"\n",
        TWO_PINS,
        "12.4",
        "shared",
    );
}

#[test]
fn a_cask_pinned_again_reaches_the_other_macs_with_an_upgrade() {
    for scenario in [
        "pin_again_with_own_tap_scenario",
        "pin_again_with_other_tap_scenario",
    ] {
        let out = printed!(scenario);
        assert!(out.contains("and kept me/mac/nova@12"), "{out}");
        assert!(out.contains("heimr upgrade"), "{out}");
        assert!(!out.contains("heimr apply"), "{out}");
        assert!(!out.contains("the same app"), "{out}");
    }
}

const MINI_PIN: &str = "[machine.Mini.packages]\ncasks = [\"me/mac/nova@12\"]\n";

#[test]
fn pin_here_what_shared_lists_scenario() {
    pin_again("", TWO_PINS, "12.4", "here");
}

#[test]
fn pin_for_all_what_one_mac_lists_scenario() {
    pin_again("", MINI_PIN, "12.4", "shared");
}

#[test]
fn pin_for_all_what_one_mac_lists_with_other_tap_scenario() {
    let url = "url = \"https://example/x.git\"\n";
    pin_again(url, MINI_PIN, "12.4", "shared");
}

#[test]
fn a_cask_pinned_into_one_more_layer_names_the_way_for_both_kinds_of_macs() {
    let has_it = "Macs that have the cask receive the new version with";
    let own =
        "heimr sync and heimr upgrade, Macs without it receive it with heimr sync and heimr apply";
    let other =
        "heimr upgrade, Macs without it receive it with heimr sync, brew update and heimr apply";
    for (scenario, way) in [
        ("pin_here_what_shared_lists_scenario", own),
        ("pin_for_all_what_one_mac_lists_scenario", own),
        (
            "pin_for_all_what_one_mac_lists_with_other_tap_scenario",
            other,
        ),
    ] {
        let out = printed!(scenario);
        assert!(out.contains("listed me/mac/nova@12"), "{out}");
        assert!(out.contains(&format!("{has_it} {way}")), "{out}");
    }
}

#[test]
fn pin_the_next_major_version_scenario() {
    pin_again("", TWO_PINS, "13.0", "shared");
}

#[test]
fn pin_the_next_major_version_for_different_macs_scenario() {
    pin_again(
        "",
        "[machine.Mini.packages]\ncasks = [\"me/mac/nova@12\", \"-me/mac/nova@13\"]\n",
        "13.0",
        "shared",
    );
}

#[test]
fn pinning_the_next_major_version_names_the_pin_with_the_same_app() {
    let out = printed!("pin_the_next_major_version_scenario");
    assert!(
        out.contains("shared also lists me/mac/nova@12, which brings the same app"),
        "{out}"
    );
    assert!(!out.contains("tool@1"), "{out}");
    for command in [
        "heimr remove me/mac/nova@12 --type cask",
        "brew uninstall --cask nova@12",
        "`heimr commit --push` shares Casks/nova@13.rb; the other Macs receive it",
    ] {
        assert!(out.contains(command), "{command}: {out}");
    }
    let apart = printed!("pin_the_next_major_version_for_different_macs_scenario");
    assert!(apart.contains("listed me/mac/nova@13"), "{apart}");
    assert!(!apart.contains("the same app"), "{apart}");
}

#[test]
fn pin_unverified_scenario() {
    if !child() {
        return;
    }
    let versioned = "Nova%20#{version}.zip";
    for (title, file) in [
        ("fixed", "latest.zip"),
        ("odd", "Nova#{version.odd_thing}.zip"),
        ("plain", versioned),
    ] {
        println!("== {title}");
        let sys = setup_as("TestMac", "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\n");
        sys.set_download(
            "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
            OFFICIAL.replace(versioned, file).as_bytes(),
        );
        let (ctx, mut state) = load(&sys);
        let pin = Pin::new("nova", "12.4").no_verify(true);
        let done = heimr::casks::pin(&ctx, &mut state, pin, "shared");
        println!("{done:?}");
        let pinned = sys
            .file_text(Path::new("/repo/Casks/nova@12.rb"))
            .unwrap_or_default();
        assert!(pinned.contains("sha256 :no_check"), "{pinned}");
    }
}

#[test]
fn a_pin_without_a_checksum_says_nothing_about_one() {
    let out = printed!("pin_unverified_scenario");
    let warned = "nova does not contain the version, so it always serves the current file";
    assert_eq!(out.matches(warned).count(), 1, "{out}");
    assert!(!out.contains("checksum"), "{out}");
    assert_eq!(out.matches("Ok(0)").count(), 3, "{out}");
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

fn key_mac(name: &str) -> FakeSystem {
    let sys = bootstrapped_mac();
    let key = format!("/Users/test/.ssh/{name}");
    sys.add_file(Path::new(&key), b"private\n");
    sys.add_file(
        Path::new(&format!("{key}.pub")),
        b"ssh-ed25519 AAAA TestMac\n",
    );
    sys
}

#[test]
fn keys_scenario() {
    if !child() {
        return;
    }
    let options = BootstrapOptions::default().yes(true);
    heimr::bootstrap::run(&key_mac("id_ed25519"), Some("id_ed25519"), options).unwrap();
    println!("== forge");
    let sys = key_mac("forge");
    heimr::bootstrap::run(&sys, Some("forge"), options).unwrap();
    println!("== named");
    sys.add_file(
        Path::new("/Users/test/.ssh/config"),
        b"Host git.example\n  IdentityFile ~/.ssh/forge\n",
    );
    heimr::bootstrap::run(&sys, Some("forge"), options).unwrap();
}

#[test]
fn a_key_ssh_does_not_try_by_itself_gets_the_lines_for_the_ssh_config() {
    let out = printed!("keys_scenario");
    let (standard, rest) = out.split_once("== forge").unwrap();
    let (forge, named) = rest.split_once("== named").unwrap();
    assert!(
        forge.contains("  Host git.example.com\n    IdentityFile ~/.ssh/forge\n"),
        "{out}"
    );
    assert!(!standard.contains("IdentityFile"), "{out}");
    assert!(!named.contains("IdentityFile"), "{out}");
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
fn doctor_keeps_an_app_ignored_in_another_spelling() {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\nignore = [\"TeXShop\"]\n"),
        &["/Applications/TeXShop.app"],
    );
    let (ctx, _) = load(&sys);
    let texts: Vec<String> = heimr::doctor::checks(&ctx)
        .unwrap()
        .iter()
        .map(|f| f.full())
        .collect();
    let has = |part: &str| texts.iter().any(|t| t.contains(part));
    assert!(has("as listed in [packages] ignore"), "{texts:?}");
    assert!(!has("TeXShop.app is not managed"), "{texts:?}");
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
            .any(|p| p.contains("Other, TestMac receive both")),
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
fn installer_without_rights_scenario() {
    if !child() {
        return;
    }
    use heimr::commands;
    for replace in [false, true] {
        let sys = pinta_mac("3.1.1");
        let index = index_json().replace(
            r#"[[\":app\",[\"Pinta.app\"]]]"#,
            r#"[[\":app\",[\"Pinta.app\"]],[\":pkg\",[\"Pinta.pkg\"]]]"#,
        );
        assert!(index.contains("Pinta.pkg"), "{index}");
        sys.add_file(
            Path::new(
                "/Users/test/Library/Caches/Homebrew/api/internal/packages.arm64_test.jws.json",
            ),
            index.as_bytes(),
        );
        downloaded(&sys, "pinta");
        sys.set_output("/usr/bin/sudo -n true", 1, "");
        let (mut ctx, mut state) = load(&sys);
        ctx.replace = replace;
        let code = commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/pinta"),
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
        let moved = sys.calls().iter().any(|c| c.starts_with("rename"));
        println!("exit {code} bundles {} moved {moved}", bundles(&sys));
    }
}

#[test]
fn a_takeover_that_waits_for_administrator_rights_is_not_called_refused() {
    let out = printed!("installer_without_rights_scenario");
    assert!(
        out.contains("pinta: its installer needs administrator rights"),
        "{out}"
    );
    assert!(!out.contains("Homebrew left"), "{out}");
    assert!(!out.contains("aside"), "{out}");
    assert_eq!(out.matches("bundles 0 moved false").count(), 2, "{out}");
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
fn an_app_goes_back_when_the_other_app_of_its_cask_cannot_be_moved() {
    use heimr::commands;
    use heimr::system::System;
    let apps = ["/Applications/Duo.app", "/Applications/Duo Helper.app"];
    for stuck in apps {
        let sys = by_hand_mac(
            &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"duo\"]\n"),
            &apps,
        );
        for app in apps {
            sys.set_output(&format!("test -w {app}"), 0, "");
        }
        downloaded(&sys, "duo");
        sys.set_output(BUNDLE, 1, "");
        sys.fail_once(&format!("rename {stuck} {stuck}.heimr-old"));
        let (mut ctx, mut state) = load(&sys);
        ctx.replace = true;
        let options = ApplyOptions::default().all(true).yes(true);
        let picked = (Some("packages"), Some("cask/duo"));
        let code = commands::apply(&ctx, &mut state, picked.0, picked.1, options).unwrap();
        assert_eq!((code, bundles(&sys)), (1, 1), "{:?}", sys.calls());
        for app in apps {
            assert!(sys.exists(Path::new(app)), "{app}: {:?}", sys.calls());
            let aside = format!("{app}.heimr-old");
            assert!(!sys.exists(Path::new(&aside)), "{:?}", sys.calls());
        }
    }
}

#[test]
fn a_failed_install_is_no_success_when_the_package_list_cannot_be_read_after_it() {
    use heimr::commands;
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"duo\"]\n"),
        &[],
    );
    sys.set_output(BUNDLE, 1, "");
    sys.set_output_after(BUNDLE, "brew info --json=v2 --installed", 1, "");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    let sel: Vec<&commands::Row> = rows
        .iter()
        .filter(|r| r.entry.key() == "packages/cask/duo")
        .collect();
    assert_eq!(sel.len(), 1);
    let applied = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert_eq!(bundles(&sys), 1);
    assert!(applied.keys.is_empty(), "{:?}", applied.keys);
}

#[test]
fn a_cask_stays_untouched_when_one_of_its_apps_belongs_to_someone_else() {
    use heimr::commands;
    use heimr::system::System;
    let helper = "/Applications/Duo Helper.app";
    let other =
        r#"{"token":"other","full_token":"other","artifacts":[{"app":["Duo Helper.app"]}]}"#;
    for owner in ["App Store", "cask"] {
        let sys = by_hand_mac(
            &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"duo\"]\n"),
            &["/Applications/Duo.app", helper],
        );
        if owner == "cask" {
            sys.set_output(
                "brew info --json=v2 --installed",
                0,
                format!(r#"{{"formulae":[],"casks":[{other}]}}"#),
            );
        } else {
            sys.add_file(&Path::new(helper).join("Contents/_MASReceipt/receipt"), b"");
        }
        sys.set_output("test -w /Applications/Duo.app", 0, "");
        sys.set_output(&format!("test -w {helper}"), 0, "");
        downloaded(&sys, "duo");
        sys.set_output_sequence(BUNDLE, &[1, 0]);
        let (mut ctx, mut state) = load(&sys);
        ctx.replace = true;
        let code = commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/duo"),
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
        assert_eq!(code, 1, "{owner}");
        assert_eq!(bundles(&sys), 0, "{owner}: {:?}", sys.calls());
        for app in ["/Applications/Duo.app", helper] {
            assert!(sys.exists(Path::new(app)), "{owner}: {app} moved");
        }
        assert!(
            !sys.calls()
                .iter()
                .any(|c| c.starts_with("rename") || c.starts_with("/usr/bin/trash")),
            "{owner}: {:?}",
            sys.calls()
        );
    }
}

fn pair_mac(apps: &[&str]) -> FakeSystem {
    let paths: Vec<String> = apps.iter().map(|a| format!("/Applications/{a}")).collect();
    let sys = by_hand_mac(
        &format!(
            "{ONLY_PACKAGES}[packages]\ntaps = [\"other/tools\"]\ncasks = [\"other/tools/pair\"]\n"
        ),
        &paths.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    for path in &paths {
        sys.set_output(&format!("test -w {path}"), 0, "");
    }
    let info = serde_json::json!({"casks": [{"token": "pair", "artifacts": [{"app": apps}]}]});
    sys.set_output(
        "brew info --json=v2 --cask other/tools/pair",
        0,
        info.to_string(),
    );
    sys.set_output(BUNDLE, 0, "");
    sys
}

#[test]
fn a_cask_from_another_tap_is_taken_over_too() {
    use heimr::commands;
    use heimr::model::Val;
    for apps in [&["Pair.app"][..], &["Pair.app", "Pair Helper.app"]] {
        let sys = pair_mac(apps);
        let (ctx, mut state) = load(&sys);
        let filter = Some("cask/other/tools/pair");
        let rows = commands::collect(&ctx, &state, Some("packages"), filter).unwrap();
        assert_eq!(rows[0].entry.mac, Some(Val::Manual(None)), "{apps:?}");
        let options = ApplyOptions::default().all(true).yes(true);
        commands::apply(&ctx, &mut state, Some("packages"), filter, options).unwrap();
        assert_eq!(bundles(&sys), 1, "{apps:?}: {:?}", sys.calls());
    }
}

const TRUST: &str = "brew trust --json=v1";

const FOREIGN: &str = "taps = [{ name = \"third/x\", url = \"https://git.example/third/x\" }]\ncasks = [\"third/x/fine\", \"stats\"]\n";

fn trust_mac(packages: &str, trusted: &str) -> FakeSystem {
    let sys = setup_as("TestMac", &format!("{ONLY_PACKAGES}{packages}"));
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
        out.contains("cask/third/x/fine: Homebrew installs nothing from the tap third/x until it is trusted on this Mac; check what it offers, then run `brew trust --tap third/x` and apply again"),
        "{out}"
    );
    assert!(!out.contains("brew bundle install failed"), "{out}");
}

#[test]
fn a_copy_installed_by_hand_stays_while_the_tap_of_its_cask_is_untrusted() {
    let sys = pair_mac(&["Pair.app"]);
    sys.set_output(TRUST, 0, "{}");
    downloaded(&sys, "other/tools/pair");
    let (mut ctx, mut state) = load(&sys);
    ctx.replace = true;
    let options = ApplyOptions::default().all(true).yes(true);
    let filter = Some("cask/other/tools/pair");
    let code = heimr::commands::apply(&ctx, &mut state, Some("packages"), filter, options).unwrap();
    assert_eq!(code, 1);
    let brewfile = sys.removed_texts(Path::new("/tmp/heimr-Brewfile")).join("");
    assert!(!brewfile.contains("cask "), "{brewfile}");
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
}

const FINE_UNREAD: &str = r#"{"token":"fine","full_token":"third/x/fine","tap":"third/x","url":"","installed":"1.0","version":"1.0","outdated":false,"pinned":false}"#;

const FINE_BEHIND: &str = r#"{"token":"fine","full_token":"third/x/fine","installed":"1.0","version":"2.0","outdated":true}"#;

const X_TRUSTED: &str = r#"{"taps":["third/x"]}"#;

fn fine_mac(packages: &str, trusted: &str, fine: &str) -> FakeSystem {
    let sys = trust_mac(&format!("[packages]\n{packages}"), trusted);
    let installed = format!(r#"{{"formulae":[],"casks":[{fine}]}}"#);
    sys.set_output("brew info --json=v2 --installed", 0, installed);
    sys.set_output("brew update --quiet", 0, "");
    sys
}

fn upgraded(sys: &FakeSystem, names: &[&str], except: &[&str]) -> i32 {
    use heimr::commands::{upgrade_named, UpgradeOptions};
    let owned = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    let (names, except) = (owned(names), owned(except));
    let (ctx, mut state) = load(sys);
    let options = UpgradeOptions::default().yes(true);
    upgrade_named(&ctx, &mut state, &names, &except, options).unwrap()
}

#[test]
fn upgrade_leaves_a_cask_from_an_untrusted_tap_out() {
    let list = "taps = [\"third/x\"]\ncasks = [\"third/x/fine\"]\n";
    for (trusted, runs) in [("{}", false), (X_TRUSTED, true)] {
        let sys = fine_mac(list, trusted, FINE_BEHIND);
        assert_eq!(upgraded(&sys, &["fine"], &[]), 1, "{trusted}");
        let ran = sys.called("brew upgrade --cask third/x/fine");
        assert_eq!(ran, runs, "{:?}", sys.calls());
    }
}

#[test]
fn an_installed_cask_from_an_untrusted_tap_counts_as_not_checked() {
    let status = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        heimr::commands::outdated(&ctx, &mut state, None, None, false).unwrap()
    };
    let survey = |sys: &FakeSystem| {
        let (ctx, mut state) = load(sys);
        let survey = heimr::commands::version_survey(&ctx, &mut state).unwrap();
        survey.unchecked
    };
    let full = "taps = [\"third/x\"]\ncasks = [\"third/x/fine\"]\n";
    for list in [full, "casks = [\"fine\"]\n", "formulae = []\n"] {
        for (trusted, code) in [("{}", 1), (X_TRUSTED, 0)] {
            let sys = fine_mac(list, trusted, FINE_UNREAD);
            assert_eq!(upgraded(&sys, &["fine"], &[]), code, "{list}{trusted}");
            assert_eq!(upgraded(&sys, &[], &[]), code, "{list}{trusted}");
            assert_eq!(status(&sys), code, "{list}{trusted}");
            assert_eq!(survey(&sys).len(), code as usize, "{list}{trusted}");
            assert!(!sys.called("brew upgrade"), "{:?}", sys.calls());
        }
    }
    let sys = fine_mac(full, "{}", FINE_UNREAD);
    assert_eq!(upgraded(&sys, &[], &["fine"]), 0);
    let pinned = FINE_UNREAD.replace("\"pinned\":false", "\"pinned\":true");
    let sys = fine_mac(full, "{}", &pinned);
    assert_eq!(upgraded(&sys, &[], &[]), 0);
    assert_eq!(status(&sys), 1);
}

#[test]
fn a_renamed_cask_is_looked_up_under_the_name_that_is_trusted() {
    let new = FINE_UNREAD.replace("\"url\"", "\"old_tokens\":[\"old\"],\"url\"");
    let list = "taps = [\"third/x\"]\ncasks = [\"third/x/old\"]\n";
    let sys = fine_mac(list, r#"{"casks":["third/x/fine"]}"#, &new);
    assert_eq!(upgraded(&sys, &[], &[]), 0);
    let sys = fine_mac(list, r#"{"casks":["third/x/old"]}"#, &new);
    assert_eq!(upgraded(&sys, &[], &[]), 1);
}

#[test]
fn unchecked_cask_scenario() {
    if !child() {
        return;
    }
    let sys = fine_mac(FOREIGN, "{}", FINE_UNREAD);
    upgraded(&sys, &["fine"], &[]);
    let (ctx, mut state) = load(&sys);
    let _ = heimr::commands::outdated(&ctx, &mut state, None, None, false).unwrap();
}

#[test]
fn a_cask_that_is_not_checked_comes_with_the_trust_command() {
    let out = printed!("unchecked_cask_scenario");
    let start = "Homebrew installs nothing from the tap third/x until it is trusted on this Mac; check what it offers, then run `brew trust --tap https://git.example/third/x` and";
    for again in ["upgrade again", "check again"] {
        assert!(out.contains(&format!("{start} {again}")), "{out}");
    }
    assert!(out.contains("not checked: fine"), "{out}");
}

#[test]
fn check_names_the_taps_nobody_trusts_here() {
    let taps = "[tap]\nname = \"me/mac\"\n\n[packages]\ntaps = [\"homebrew/core\", \"homebrew/x\", \"SveWro/tap\", \"plain/y\", { name = \"third/x\", url = \"https://git.example/x y\" }]\nformulae = [\"jq\", \"SveWro/tap/heimr\"]\ncasks = [\"me/mac/fine\", \"other/z/fine\"]\n";
    let named = |trusted: &str| {
        let sys = trust_mac(taps, trusted);
        let (ctx, _) = load(&sys);
        let notes = heimr::commands::trust_notes(&ctx);
        let command = |n: &String| n.split_once("brew trust --tap ").unwrap().1.to_string();
        notes.iter().map(command).collect::<Vec<_>>()
    };
    assert_eq!(
        named(r#"{"formulae":["svewro/tap/heimr"]}"#),
        ["other/z", "plain/y", "'https://git.example/x y'"]
    );
    let rest =
        r#"{"taps":["svewro/tap","plain/y","https://git.example/x y"],"casks":["other/z/fine"]}"#;
    assert_eq!(named(rest), Vec::<String>::new());
    assert_eq!(named("{}").len(), 4);
    let sys = trust_mac(
        "[packages]\ntaps = [{ name = \"third/x\", trusted = true }]\n",
        "{}",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(heimr::commands::trust_notes(&ctx), Vec::<String>::new());
    for (packages, asked) in [("formulae = [\"jq\"]\n", false), (FOREIGN, true)] {
        let sys = trust_mac(&format!("[packages]\n{packages}"), "");
        sys.set_output_full(TRUST, 1, "", "Error: something\n");
        let (ctx, _) = load(&sys);
        assert_eq!(heimr::commands::trust_notes(&ctx), Vec::<String>::new());
        assert_eq!(sys.called(TRUST), asked);
    }
}

#[test]
fn login_tap_scenario() {
    if !child() {
        return;
    }
    print_with_a_tap_at(
        "https://me:s3cret@git.example/third/x",
        "https://me:s3cret@git.example/z",
    );
}

#[test]
fn token_tap_scenario() {
    if !child() {
        return;
    }
    print_with_a_tap_at(
        "https://git.example/third/x?private_token=k3-s3cret-one",
        "https://git.example/z?a=1&token=k3-s3cret-one",
    );
}

fn print_with_a_tap_at(tap: &str, server: &str) {
    let list = format!("taps = [{{ name = \"third/homebrew-x\", url = \"{tap}\" }}] # heimr: not a secret\ncasks = [\"third/x/fine\"]\n\n[defaults.\"dev.t\"]\nserver = \"{server}\" # heimr: not a secret\n");
    let sys = fine_mac(&list, "{}", FINE_UNREAD);
    upgraded(&sys, &["fine"], &[]);
    let (ctx, mut state) = load(&sys);
    let every = heimr::commands::StatusOptions::default().json(true);
    heimr::commands::status(&ctx, &mut state, None, None, every).unwrap();
    for note in heimr::commands::trust_notes(&ctx) {
        println!("{note}");
    }
    heimr::commands::plan(&ctx, &mut state, Some("packages"), None, Default::default()).unwrap();
    let options = ApplyOptions::default().yes(true);
    let filter = Some("tap/third/homebrew-x");
    heimr::commands::apply(&ctx, &mut state, Some("packages"), filter, options).unwrap();
    let brewfile = sys.removed_texts(Path::new("/tmp/heimr-Brewfile")).join("");
    println!(
        "taps {}",
        brewfile.matches("tap \"third/homebrew-x\"").count()
    );
}

#[test]
fn a_token_in_an_address_is_not_printed() {
    let out = printed!("token_tap_scenario");
    for shown in [
        "add to Homebrew from https://git.example/third/x?private_token=***",
        r#""repo": "\"https://git.example/z?a=1&token=***\""#,
        "add it with `heimr apply packages tap/third/homebrew-x`",
        "taps 1",
    ] {
        assert!(out.contains(shown), "{shown}\n{out}");
    }
    assert!(!out.contains("s3cret"), "{out}");
}

#[test]
fn a_tap_with_a_login_is_added_before_it_is_trusted_by_name() {
    let out = printed!("login_tap_scenario");
    let start = "Homebrew installs nothing from the tap third/x until it is trusted on this Mac; add it with `heimr apply packages tap/third/homebrew-x`, check what it offers, then run ";
    for end in [
        "`brew trust --tap third/x` and upgrade again",
        "brew trust --tap third/x\n",
    ] {
        assert!(out.contains(&format!("{start}{end}")), "{end}\n{out}");
    }
    assert!(out.contains("taps 1"), "{out}");
    assert!(
        out.contains(r#""repo": "\"https://***@git.example/z\"""#),
        "{out}"
    );
    assert!(!out.contains("s3cret"), "{out}");
}

#[test]
fn an_installed_cask_from_another_tap_is_not_asked_about() {
    let sys = pair_mac(&["Pair.app"]);
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[{"token":"pair","full_token":"other/tools/pair"}]}"#,
    );
    let (ctx, state) = load(&sys);
    heimr::commands::collect(&ctx, &state, Some("packages"), None).unwrap();
    assert!(
        !sys.called("brew info --json=v2 --cask"),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn no_index_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"duo\"]\n"),
    );
    sys.set_output(
        "brew info --json=v2 --installed",
        0,
        r#"{"formulae":[],"casks":[]}"#,
    );
    sys.set_output(
        "brew info --json=v2 --cask duo",
        0,
        r#"{"casks":[{"token":"duo","artifacts":[{"app":["Duo.app"]}]}]}"#,
    );
    sys.add_dir(Path::new(DUO));
    println!("exit {}, {} bundles", apply_duo(&sys), bundles(&sys));
}

#[test]
fn without_the_index_an_app_in_place_is_not_said_to_belong_to_someone() {
    let out = printed!("no_index_scenario");
    assert!(out.contains("exit 1, 0 bundles"), "{out}");
    assert!(!out.contains("belongs to another"), "{out}");
    assert!(out.contains("run brew update, then apply again"), "{out}");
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

const ELEMENT: &str = "/Applications/Element.app";

fn two_copies(casks: &str, stray: &str) -> FakeSystem {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [{casks}]\n"),
        &[ELEMENT, stray],
    );
    for app in [ELEMENT, stray] {
        sys.set_output(&format!("test -w {app}"), 0, "");
    }
    sys.set_output(BUNDLE, 0, "");
    sys
}

#[test]
fn a_second_copy_elsewhere_does_not_block_the_takeover() {
    use heimr::commands;
    for stray in [
        "/Users/test/Applications/Element.app",
        "/Applications/Archive/Element.app",
    ] {
        let sys = two_copies("\"element\"", stray);
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/element")).unwrap();
        assert_eq!(rows[0].entry.note, None, "{stray}");
        commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/element"),
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
        assert_eq!(bundles(&sys), 1, "{stray}: {:?}", sys.calls());
    }
}

#[test]
fn a_copy_in_the_folder_of_the_entry_counts_before_the_one_in_applications() {
    use heimr::commands;
    let sys = two_copies(
        "{ name = \"element\", appdir = \"/Applications/Archive\" }",
        "/Applications/Archive/Element.app",
    );
    let (ctx, mut state) = load(&sys);
    commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(bundles(&sys), 1, "{:?}", sys.calls());
}

#[test]
fn capture_takes_the_folder_that_apply_accepts_when_there_are_two_copies() {
    use heimr::commands;
    for stray in [
        "/Users/test/Applications/Element.app",
        "/Applications/Archive/Element.app",
    ] {
        let sys = two_copies("", stray);
        let (ctx, mut state) = load(&sys);
        commands::capture_to(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/element"),
            CaptureOptions::default().yes(true),
        )
        .unwrap();
        let text = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
        assert!(!text.contains("appdir"), "{stray}: {text}");
        let (ctx, mut state) = load(&sys);
        commands::apply(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/element"),
            ApplyOptions::default().all(true).yes(true),
        )
        .unwrap();
        assert_eq!(bundles(&sys), 1, "{stray}: {:?}", sys.calls());
    }
}

const OFFICE: &str = "/Users/test/Applications/Bu\u{308}ro/Element.app";

fn office_mac() -> FakeSystem {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [{{ name = \"element\", appdir = \"~/Applications/B\u{fc}ro\" }}]\n"),
        &[OFFICE],
    );
    sys.set_output(
        "test -w /Users/test/Applications/B\u{fc}ro/Element.app",
        0,
        "",
    );
    sys.set_output(BUNDLE, 0, "");
    sys
}

fn apply_element(sys: &FakeSystem) {
    let (ctx, mut state) = load(sys);
    heimr::commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/element"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
}

#[test]
fn a_folder_with_a_decomposed_name_is_the_folder_of_the_entry() {
    use heimr::commands;
    for stray in [None, Some("/Applications/Element.app")] {
        let sys = office_mac();
        if let Some(stray) = stray {
            sys.add_dir(Path::new(stray));
        }
        let (ctx, mut state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/element")).unwrap();
        let note = rows[0].entry.note.clone().unwrap_or_default();
        assert!(!note.contains("the entry installs into"), "{note}");
        let texts: Vec<String> = heimr::doctor::checks(&ctx)
            .unwrap()
            .iter()
            .map(|f| f.full())
            .collect();
        assert!(
            !texts.iter().any(|t| t.contains("It needs appdir")),
            "{texts:?}"
        );
        let before = sys.file_text(Path::new("/repo/heimr.toml"));
        let options = CaptureOptions::default().yes(true);
        commands::capture_to(
            &ctx,
            &mut state,
            Some("packages"),
            Some("cask/element"),
            options,
        )
        .unwrap();
        assert_eq!(sys.file_text(Path::new("/repo/heimr.toml")), before);
        apply_element(&sys);
        assert_eq!(bundles(&sys), 1, "{stray:?}: {:?}", sys.calls());
    }
}

const DUO: &str = "/Applications/Duo.app";

fn duo_apart(entry: &str, helper: &str) -> FakeSystem {
    duo_mac(entry, &[DUO, helper])
}

fn duo_mac(entry: &str, apps: &[&str]) -> FakeSystem {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [{entry}]\n"),
        apps,
    );
    for app in apps {
        sys.set_output(&format!("test -w {app}"), 0, "");
    }
    sys.set_output(BUNDLE, 0, "");
    sys
}

fn apply_duo(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    heimr::commands::apply(
        &ctx,
        &mut state,
        Some("packages"),
        Some("cask/duo"),
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap()
}

#[test]
fn a_cask_stays_untouched_when_its_apps_are_in_two_folders() {
    use heimr::commands;
    let at_home = "{ name = \"duo\", appdir = \"~/Applications\" }";
    for (entry, helper, here, target) in [
        (
            "\"duo\"",
            "/Users/test/Applications/Duo Helper.app",
            "/Users/test/Applications",
            "/Applications",
        ),
        (
            "\"duo\"",
            "/Applications/Archive/Duo Helper.app",
            "/Applications/Archive",
            "/Applications",
        ),
        (
            at_home,
            "/Users/test/Applications/Duo Helper.app",
            "/Applications",
            "/Users/test/Applications",
        ),
    ] {
        let sys = duo_apart(entry, helper);
        assert_eq!(apply_duo(&sys), 1, "{entry} {helper}");
        assert_eq!(bundles(&sys), 0, "{entry} {helper}: {:?}", sys.calls());
        let (ctx, state) = load(&sys);
        let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/duo")).unwrap();
        assert_eq!(
            rows[0].entry.note.as_deref(),
            Some(
                format!(
                    "in {here}, the entry installs into {target}; move all its apps into {target} first"
                )
                .as_str()
            )
        );
    }
}

#[test]
fn a_newer_version_of_a_cask_in_two_folders_brings_no_capture_hint() {
    use heimr::commands;
    let helper = "/Users/test/Applications/Duo Helper.app";
    let sys = duo_apart("\"duo\"", helper);
    sys.add_file(
        &Path::new(helper).join("Contents/Info.plist"),
        &info_plist("CFBundleShortVersionString", "1.0"),
    );
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/duo")).unwrap();
    let versions = rows[0].entry.versions.as_ref().expect("versions");
    assert!(versions.newer().is_some(), "{versions:?}");
    let hints = commands::version_hints(&ctx, &rows, &[&rows[0]], None, false);
    assert!(hints.is_empty(), "{hints:?}");
}

#[test]
fn a_cask_with_two_apps_is_taken_over_when_only_a_second_copy_is_elsewhere() {
    let sys = duo_apart("\"duo\"", "/Applications/Duo Helper.app");
    sys.add_dir(Path::new("/Users/test/Applications/Duo Helper.app"));
    apply_duo(&sys);
    assert_eq!(bundles(&sys), 1, "{:?}", sys.calls());
}

#[test]
fn apps_in_two_folders_scenario() {
    if !child() {
        return;
    }
    let sys = duo_apart("\"duo\"", "/Users/test/Applications/Duo Helper.app");
    let (ctx, mut state) = load(&sys);
    heimr::commands::status(
        &ctx,
        &mut state,
        Some("packages"),
        None,
        heimr::commands::StatusOptions::default(),
    )
    .unwrap();
    println!("== apply");
    apply_duo(&sys);
}

#[test]
fn a_cask_whose_apps_are_in_two_folders_is_not_sent_to_capture() {
    let out = printed!("apps_in_two_folders_scenario");
    let (status, apply) = out.split_once("== apply").expect(&out);
    assert!(
        !status.contains("apply lets Homebrew take it over"),
        "{out}"
    );
    assert!(!out.contains("heimr capture packages cask/duo"), "{out}");
    assert!(
        apply.contains("move all its apps into /Applications first"),
        "{out}"
    );
}

fn checked(sys: &FakeSystem, app: &str) -> String {
    let (ctx, _) = load(sys);
    let findings = heimr::doctor::checks(&ctx).unwrap();
    let found = findings.iter().find(|f| f.text.starts_with(app));
    found
        .unwrap_or_else(|| panic!("{app}: {findings:?}"))
        .full()
}

#[test]
fn check_and_apply_agree_on_a_cask_in_two_folders() {
    let sys = duo_apart("\"duo\"", "/Users/test/Applications/Duo Helper.app");
    for app in [DUO, "~/Applications/Duo Helper.app"] {
        let text = checked(&sys, app);
        assert!(
            text.contains("move all its apps into /Applications first"),
            "{text}"
        );
        assert!(!text.contains("appdir"), "{text}");
        assert!(!text.contains("heimr apply"), "{text}");
    }
    let whole = duo_apart("\"duo\"", "/Applications/Duo Helper.app");
    let text = checked(&whole, DUO);
    assert!(text.contains("heimr apply packages cask/duo"), "{text}");
}

const DUO_AT_HOME: [&str; 2] = [
    "/Users/test/Applications/Duo.app",
    "/Users/test/Applications/Sub/Duo Helper.app",
];

#[test]
fn two_folders_are_named_at_once_when_neither_is_the_folder_of_the_entry() {
    use heimr::areas::Area;
    use heimr::commands;
    let sys = duo_mac("\"duo\"", &DUO_AT_HOME);
    let advice = "move all its apps into /Applications first";
    for app in [
        "~/Applications/Duo.app",
        "~/Applications/Sub/Duo Helper.app",
    ] {
        let text = checked(&sys, app);
        assert!(text.contains("are in different folders"), "{text}");
        assert!(text.contains(advice), "{text}");
        assert!(!text.contains("heimr capture"), "{text}");
        assert!(!text.contains("heimr apply"), "{text}");
    }
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("packages"), Some("cask/duo")).unwrap();
    let note = rows[0].entry.note.clone().unwrap_or_default();
    assert!(note.ends_with(advice), "{note}");
    let done = heimr::areas::packages::Packages
        .apply(&ctx, &[&rows[0].entry])
        .unwrap();
    assert!(
        done.notes.iter().any(|n| n.ends_with(advice)),
        "{:?}",
        done.notes
    );
    let options = ApplyOptions::default().all(true).yes(true);
    let picked = (Some("packages"), Some("cask/duo"));
    let code = commands::apply(&ctx, &mut state, picked.0, picked.1, options).unwrap();
    assert_eq!((code, bundles(&sys)), (1, 0), "{:?}", sys.calls());
}

#[test]
fn a_second_copy_does_not_part_the_apps_of_a_cask() {
    let home = [
        "/Users/test/Applications/Duo Helper.app",
        "/Users/test/Applications/Duo.app",
        "/Users/test/Applications/Sub/Duo.app",
    ];
    let text = checked(&duo_mac("\"duo\"", &home), "~/Applications/Duo.app");
    assert!(text.contains("heimr capture packages cask/duo"), "{text}");
    let text = checked(&duo_mac("", &home), "~/Applications/Duo.app");
    assert!(text.contains("heimr apply packages cask/duo"), "{text}");
}

#[test]
fn an_unlisted_cask_in_two_folders_is_not_sent_to_apply() {
    for (apps, target) in [
        (DUO_AT_HOME, "~/Applications"),
        ([DUO, DUO_AT_HOME[1]], "/Applications"),
    ] {
        let sys = duo_mac("", &apps);
        for app in [
            "~/Applications/Sub/Duo Helper.app",
            &apps[0].replace("/Users/test", "~"),
        ] {
            let text = checked(&sys, app);
            let advice = format!("move all its apps into {target} first");
            assert!(text.contains(&advice), "{text}");
            assert!(text.contains("heimr capture packages cask/duo"), "{text}");
            assert!(!text.contains("heimr apply"), "{text}");
        }
    }
}

#[test]
fn check_records_another_folder_before_the_takeover() {
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"element\"]\n"),
        &["/Users/test/Applications/Element.app"],
    );
    let text = checked(&sys, "~/Applications/Element.app");
    let capture = text.find("heimr capture packages cask/element");
    let apply = text.find("heimr apply packages cask/element");
    assert!(capture.is_some() && capture < apply, "{text}");
}

#[test]
fn doctor_calls_a_stray_copy_a_second_copy() {
    let stray = "/Users/test/Applications/Element.app";
    let sys = two_copies("\"element\"", stray);
    let (ctx, _) = load(&sys);
    let texts: Vec<String> = heimr::doctor::checks(&ctx)
        .unwrap()
        .iter()
        .map(|f| f.full())
        .collect();
    let of = |app: &str| {
        texts
            .iter()
            .find(|t| t.contains(app))
            .unwrap_or_else(|| panic!("{app}: {texts:?}"))
    };
    let second = of("~/Applications/Element.app");
    assert!(
        second.contains("is a second copy of /Applications/Element.app"),
        "{second}"
    );
    assert!(!second.contains("appdir"), "{second}");
    assert!(
        of("/Applications/Element.app is installed by hand").contains("heimr apply packages"),
        "{texts:?}"
    );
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
fn leftover_aside_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    for app in [
        "/Applications/Pinta.app.heimr-old",
        "/Applications/Tools/My App.app.heimr-old-2",
        "/Users/test/Applications/Nova.app.heimr-old",
        "/Users/test/Applications/Nova.app",
        "/Applications/Else.app",
    ] {
        sys.add_file(&Path::new(app).join("Contents/Info.plist"), b"");
    }
    let (ctx, mut state) = load(&sys);
    let options = ApplyOptions::default().yes(true);
    println!("APPLY");
    let _ = heimr::commands::apply(&ctx, &mut state, Some("packages"), None, options);
    println!("DOTFILES");
    let _ = heimr::commands::apply(&ctx, &mut state, Some("files"), None, options);
    println!("DOCTOR");
    for found in heimr::doctor::checks(&ctx).unwrap() {
        println!("{}", found.full());
    }
}

#[test]
fn an_app_left_aside_by_an_interrupted_apply_is_named() {
    let run = rerun!("leftover_aside_scenario");
    let out = String::from_utf8_lossy(&run.stdout).into_owned();
    let err = String::from_utf8_lossy(&run.stderr).into_owned();
    let doctor = &out[out.find("DOCTOR").unwrap_or_else(|| panic!("{out}{err}"))..];
    let before = format!("{}{err}", &out[..out.find("DOCTOR").unwrap()]);
    for said in [before.as_str(), doctor] {
        for back in [
            "mv /Applications/Pinta.app.heimr-old /Applications/Pinta.app",
            "mv '/Applications/Tools/My App.app.heimr-old-2' '/Applications/Tools/My App.app'",
        ] {
            assert_eq!(said.matches(back).count(), 1, "{back}\n{said}");
        }
        assert!(said.contains("~/Applications/Nova.app.heimr-old"), "{said}");
        assert!(!said.contains("mv /Users/test/Applications/Nova"), "{said}");
        assert!(!said.contains("Else.app.heimr-old"), "{said}");
    }
}

#[test]
fn one_command_per_missing_app_when_several_copies_were_left_aside() {
    let sys = setup_as("TestMac", ONLY_PACKAGES);
    let copies = ["", "-2", "-10"].map(|n| format!("/Applications/Pinta.app.heimr-old{n}"));
    for app in &copies {
        sys.add_file(&Path::new(app).join("Contents/Info.plist"), b"");
    }
    let (ctx, _) = load(&sys);
    let left = heimr::commands::left_aside(&ctx);
    assert_eq!(left.len(), 3);
    let back: Vec<&String> = left.iter().filter_map(|l| l.back.as_ref()).collect();
    assert_eq!(
        back,
        ["mv /Applications/Pinta.app.heimr-old-10 /Applications/Pinta.app"]
    );
    for old in left.iter().filter(|l| l.back.is_none()) {
        assert!(old.what.contains("is an older copy"), "{}", old.what);
        assert!(
            old.what.contains("once /Applications/Pinta.app is back"),
            "{}",
            old.what
        );
    }
}

fn after_the_second_install(works: bool, path: &'static str, text: &'static [u8]) -> Replaced {
    use heimr::system::System;
    let sys = std::sync::Arc::new(pinta_mac("3.1.1"));
    downloaded(&sys, "pinta");
    sys.set_output_sequence(BUNDLE, &[1, i32::from(!works)]);
    let later = sys.clone();
    sys.set_program("/bin/ps", move |_| {
        if later.exists(Path::new(PINTA_ASIDE)) {
            later.add_file(Path::new(path), text);
            if works {
                later.set_output("brew info --json=v2 --installed", 0, PINTA_THERE);
            }
        }
        heimr::system::Output {
            code: 0,
            stdout: Vec::new(),
            stderr: String::new(),
        }
    });
    let done = {
        let (mut ctx, mut state) = load(&sys);
        ctx.replace = true;
        let options = ApplyOptions::default().all(true).yes(true);
        let filter = Some("cask/pinta");
        heimr::commands::apply(&ctx, &mut state, Some("packages"), filter, options)
    };
    let moved = format!("rename /Applications/Pinta.app {PINTA_ASIDE}");
    assert!(sys.called(&moved), "{:?}", sys.calls());
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
    (sys, done)
}

type Replaced = (std::sync::Arc<FakeSystem>, anyhow::Result<i32>);

const PINTA_THERE: &str = r#"{"formulae":[],"casks":[{"token":"pinta","full_token":"pinta","installed":"3.1.2","artifacts":[{"app":["Pinta.app"]}]}]}"#;
const PINTA_ASIDE: &str = "/Applications/Pinta.app.heimr-old";
const PINTA_INFO: &str = "/Applications/Pinta.app/Contents/Info.plist";

#[test]
fn an_apply_that_breaks_off_puts_the_old_copy_back() {
    use heimr::system::System;
    let (sys, done) = after_the_second_install(true, "/state.json", b"{broken");
    let error = format!("{:#}", done.unwrap_err());
    assert!(error.contains("cannot parse state file"), "{error}");
    let there = sys.file(Path::new(PINTA_INFO));
    let old = info_plist("CFBundleShortVersionString", "3.1.1");
    assert_eq!(there, Some(old));
    assert!(!sys.exists(Path::new(PINTA_ASIDE)), "{:?}", sys.calls());
}

#[test]
fn a_new_app_in_the_place_of_the_old_copy_stays_after_a_failed_install() {
    let (sys, done) = after_the_second_install(false, PINTA_INFO, b"new");
    assert_eq!(done.unwrap(), 1);
    assert_eq!(sys.file(Path::new(PINTA_INFO)), Some(b"new".to_vec()));
    let aside = format!("{PINTA_ASIDE}/Contents/Info.plist");
    let old = info_plist("CFBundleShortVersionString", "3.1.1");
    assert_eq!(sys.file(Path::new(&aside)), Some(old));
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
fn misplaced_plan_scenario() {
    if !child() {
        return;
    }
    let sys = by_hand_mac(
        &format!("{ONLY_PACKAGES}[packages]\ncasks = [\"element\"]\n"),
        &["/Users/test/Applications/Element.app"],
    );
    let (ctx, state) = load(&sys);
    let filter = Some("cask/element");
    let rows = heimr::commands::collect(&ctx, &state, Some("packages"), filter).unwrap();
    let packages = crate::support::area("packages");
    println!("asked: {}", packages.describe(&ctx, &rows[0].entry));
    println!("== apply");
    apply_element(&sys);
}

#[test]
fn the_table_before_apply_gives_the_folder_and_the_advice_once() {
    let out = printed!("misplaced_plan_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (asked, rest) = flat.split_once("== apply").expect(&out);
    let (table, _) = rest.split_once("element: the app").expect(&out);
    for text in [asked, table] {
        assert_eq!(
            text.matches("records its folder first").count(),
            1,
            "{text}"
        );
        assert_eq!(
            text.matches("/Users/test/Applications").count(),
            1,
            "{text}"
        );
        assert!(
            text.contains("the copy installed by hand is in /Users"),
            "{text}"
        );
    }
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
fn a_tap_without_url_follows_the_checked_copy_and_never_the_shared_remote() {
    let sys = setup_as("Air", "[machine.Air]\n\n[tap]\nname = \"me/mac\"\n");
    sys.set_output(
        "git -C /repo remote get-url origin",
        0,
        "ssh://forge/me/mac-config.git\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.tap, Some(("me/mac".into(), "/repo".into())));
    let line = heimr::areas::packages::brewfile_line(
        &ctx.desired,
        &ctx.home,
        heimr::areas::packages::PackageKind::Tap,
        "me/mac",
    )
    .unwrap();
    assert_eq!(line, "tap \"me/mac\", \"/repo\", trusted: true");
    assert!(!line.contains("forge"), "{line}");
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
fn quiet_bootstrap_scenario() {
    if !child() {
        return;
    }
    let quiet = heimr::ui::Flags {
        quiet: true,
        ..Default::default()
    };
    heimr::ui::init(heimr::ui::Choice::Never, quiet);
    let sys = bootstrapped_mac();
    let options = BootstrapOptions::default().interactive(true);
    assert_eq!(heimr::bootstrap::run(&sys, None, options).unwrap(), 0);
    assert_eq!(
        sys.file_text(Path::new("/Users/test/.zprofile")).unwrap(),
        "export A=1\n"
    );
}

#[test]
fn quiet_bootstrap_asks_nothing() {
    let text = printed!("quiet_bootstrap_scenario");
    assert!(text.contains("1 passed"), "{text}");
    assert!(!text.contains("to ~/.zprofile"), "{text}");
}

#[test]
fn bootstrap_with_stderr_in_a_file_scenario() {
    if !child() {
        return;
    }
    let sys = bootstrapped_mac();
    let options = BootstrapOptions::default().interactive(true);
    assert_eq!(heimr::bootstrap::run(&sys, None, options).unwrap(), 0);
}

#[test]
fn bootstrap_asks_nothing_where_the_question_would_not_be_seen() {
    let text = printed!("bootstrap_with_stderr_in_a_file_scenario");
    assert!(text.contains("1 passed"), "{text}");
    assert!(!text.contains("to ~/.zprofile so that"), "{text}");
    assert!(
        text.contains("warning: ~/.zprofile does not load Homebrew"),
        "{text}"
    );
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
fn doctor_names_no_missing_tool_while_packages_are_switched_off() {
    let off = ONLY_PACKAGES.replace("files = false", "files = false\npackages = false");
    let tools =
        "[packages]\nformulae = [\"uv\"]\ncargo = [\"bat\"]\nnpm = [\"serve\"]\nuv = [\"ruff\"]\n";
    for (manage, named) in [(ONLY_PACKAGES, 3), (off.as_str(), 0)] {
        let sys = by_hand_mac(&format!("{manage}{tools}"), &[]);
        let (ctx, _) = load(&sys);
        let texts: Vec<String> = heimr::doctor::checks(&ctx)
            .unwrap()
            .iter()
            .map(|f| f.full())
            .collect();
        let missing = texts.iter().filter(|t| t.contains("is not on PATH"));
        assert_eq!(missing.count(), named, "{texts:?}");
    }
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

#[test]
fn cask_pin_for_another_mac_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[machine.Mini.packages]\ncasks = [\"nova\"]\n",
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    let (ctx, mut state) = load(&sys);
    let pin = Pin::new("nova", "12.4").no_verify(true);
    heimr::casks::pin(&ctx, &mut state, pin, "here").unwrap();
    heimr::ui::finish();
}

#[test]
fn cask_pin_names_the_layer_of_another_mac_in_the_removal() {
    let out = crate::support::printed!("cask_pin_for_another_mac_scenario");
    assert!(
        out.contains("heimr remove nova --type cask --to machine:Mini"),
        "{out}"
    );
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

#[test]
fn doctor_tells_a_missing_homebrew_from_one_off_the_path() {
    let texts = |sys: &heimr::fake::FakeSystem| -> String {
        let (ctx, _) = load(sys);
        let found = heimr::doctor::checks(&ctx).unwrap();
        found.iter().map(|f| f.full() + "\n").collect()
    };
    let sys = setup_as("TestMac", "[machine.TestMac]\n");
    assert!(texts(&sys).contains("Homebrew is missing"));
    sys.add_file(Path::new("/opt/homebrew/bin/brew"), b"#!/bin/bash\n");
    let found = texts(&sys);
    assert!(!found.contains("Homebrew is missing"), "{found}");
    assert!(found.contains("brew shellenv"), "{found}");
}

#[test]
fn a_cask_in_a_subfolder_goes_by_its_file_name_as_in_homebrew() {
    let sys = setup_as(
        "TestMac",
        &format!(
            "{ONLY_PACKAGES}[tap]\nname = \"me/mac\"\nurl = \"https://git.example.com/me/mac.git\"\n\n[packages]\ntaps = [\"me/mac\"]\ncasks = [\"me/mac/sub@1\"]\n"
        ),
    );
    sys.add_file(
        Path::new("/repo/Casks/n/sub@1.rb"),
        b"cask \"sub@1\" do\n  version \"1.0\"\n  app \"Sub.app\"\nend\n",
    );
    let (ctx, _) = load(&sys);
    let own = heimr::casks::own_casks(&ctx).unwrap();
    let seen: Vec<(&str, &str)> = own
        .iter()
        .map(|(t, c)| (t.as_str(), c.file.as_str()))
        .collect();
    assert_eq!(seen, [("sub@1", "n/sub@1.rb")]);
    assert_eq!(heimr::commands::check(&ctx, false).unwrap(), 0);

    let tap = "/opt/homebrew/Library/Taps/me/homebrew-mac";
    sys.set_output("brew --repository", 0, "/opt/homebrew\n");
    sys.add_file(&Path::new(tap).join("Casks/n/sub@1.rb"), b"an older one");
    assert_eq!(
        heimr::taps::own_casks_behind(&ctx, &["sub@1"]),
        ["sub@1"],
        "a cask that was not pushed is noticed in a subfolder too"
    );
}

#[test]
fn a_pinned_cask_in_a_subfolder_is_written_where_it_lies() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[tap]\nname = \"Me/mac\"\n");
    let place = Path::new("/repo/Casks/n/nova@12.rb");
    let old = pin_text(OFFICIAL, "nova", "nova@12", "12.1", None).unwrap();
    sys.add_file(place, old.as_bytes());
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova.rb",
        OFFICIAL.as_bytes(),
    );
    let zip = "https://panic.com/download/nova/Nova%2012.4.zip";
    sys.set_download(zip, b"ZIPDATA");
    let (ctx, mut state) = load(&sys);
    heimr::casks::pin(&ctx, &mut state, Pin::new("nova", "12.4"), "shared").unwrap();
    assert!(sys.file_text(place).unwrap().contains("version \"12.4\""));
    assert!(sys.file(Path::new("/repo/Casks/nova@12.rb")).is_none());
}

#[test]
fn add_finds_an_own_cask_in_a_subfolder_and_in_any_spelling() {
    for typed in ["nova@12", "me/mac/nova@12", "Me/mac/nova@12"] {
        let sys = setup_as("TestMac", "[machine.TestMac]\n\n[tap]\nname = \"Me/mac\"\n");
        let text = pin_text(OFFICIAL, "nova", "nova@12", "12.4", None).unwrap();
        sys.add_file(Path::new("/repo/Casks/n/nova@12.rb"), text.as_bytes());
        let (ctx, mut state) = load(&sys);
        let added = heimr::search::add(&ctx, &mut state, typed, AddOptions::default(), "shared");
        added.unwrap_or_else(|e| panic!("{typed}: {e:#}"));
        let toml = sys.file_text(Path::new("/repo/heimr.toml")).unwrap();
        assert!(toml.contains("casks = [\"Me/mac/nova@12\"]"), "{toml}");
        assert!(!toml.contains("taps"), "{toml}");
    }
}

#[test]
fn a_cask_that_already_names_its_version_gets_no_second_one() {
    use heimr::casks::unnumbered;
    assert_eq!(unnumbered("nova@12"), "nova");
    assert_eq!(unnumbered("nova"), "nova");
    assert_eq!(unnumbered("firefox@beta"), "firefox@beta");
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n",
    );
    sys.set_download(
        "https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/Casks/n/nova@12.rb",
        OFFICIAL.replace("\"nova\"", "\"nova@12\"").as_bytes(),
    );
    sys.set_download(
        "https://panic.com/download/nova/Nova%2012.4.zip",
        b"ZIPDATA",
    );
    let (ctx, mut state) = load(&sys);
    heimr::casks::pin(&ctx, &mut state, Pin::new("nova@12", "12.4"), "shared").unwrap();
    let file = sys.file_text(Path::new("/repo/Casks/nova@12.rb"));
    assert!(file.is_some_and(|f| f.contains("cask \"nova@12\" do")));
}

#[test]
fn bootstrap_key_without_its_public_half_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = bootstrapped_mac();
    sys.add_file(Path::new("/Users/test/.ssh/forge"), b"private\n");
    heimr::bootstrap::run(&sys, Some("forge"), BootstrapOptions::default()).unwrap();
}

#[test]
fn bootstrap_names_the_missing_public_key() {
    let out = crate::support::printed!("bootstrap_key_without_its_public_half_scenario");
    assert!(
        out.contains("ssh-keygen -y -f ~/.ssh/forge > ~/.ssh/forge.pub"),
        "{out}"
    );
}

#[test]
fn a_cask_goes_to_homebrew_where_it_does_not_ask_for_trust() {
    let sys = trust_mac(&format!("[packages]\n{FOREIGN}"), "{}");
    sys.set_variable("HOMEBREW_NO_REQUIRE_TAP_TRUST", "1");
    let (_, brewfile) = apply_packages(&sys);
    assert!(brewfile.contains("cask \"third/x/fine\""), "{brewfile}");
    let (ctx, _) = load(&sys);
    assert!(heimr::taps::untrusted_taps(&ctx).is_empty());
    let sys = trust_mac(&format!("[packages]\n{FOREIGN}"), "{}");
    sys.set_variable("HOMEBREW_NO_REQUIRE_TAP_TRUST", "");
    let (_, brewfile) = apply_packages(&sys);
    assert!(!brewfile.contains("third/x/fine"), "{brewfile}");
}

fn cask_versions(about: &str) -> heimr::model::Versions {
    let info = format!(
        r#"{{"formulae":[],"casks":[{{"token":"tool","full_token":"tool","outdated":true,"pinned":false,{about}}}]}}"#
    );
    let mut inst = heimr::areas::packages::Installed::default();
    heimr::areas::packages::parse_brew_info(info.as_bytes(), &mut inst).unwrap();
    let id = heimr::model::EntryId::parse(heimr::areas::AreaKind::Packages, "cask/tool").unwrap();
    inst.versions[&id].clone()
}

#[test]
fn the_version_homebrew_installed_counts_for_a_cask() {
    for (installed, app, updates, shown) in [
        ("1.2", "\"1.1\"", "null", "1.2"),
        ("1.2,77", "\"Tool Tool-1.1\"", "false", "1.2,77"),
        ("1.2", "\"1.1\"", "true", "1.1"),
        ("1.2", "\"1.3\"", "null", "1.3"),
        ("1.2", "\"0.0\"", "true", "1.2"),
    ] {
        let versions = cask_versions(&format!(
            r#""installed":"{installed}","version":"1.4","auto_updates":{updates},"bundle_short_version":{app}"#
        ));
        assert_eq!(versions.installed, shown, "{installed} {app} {updates}");
        assert!(versions.outdated, "{installed} {app} {updates}");
    }
    let versions = cask_versions(
        r#""installed":null,"version":"1.4","auto_updates":null,"bundle_short_version":"1.1""#,
    );
    assert_eq!(versions.installed, "1.1");
}
