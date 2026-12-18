use crate::support::{load, setup_as};
use heimr::commands;
use heimr::commands::ApplyOptions;
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use std::path::{Path, PathBuf};

#[test]
fn check_names_unknown_and_misplaced_keys() {
    let sys = setup_as("Air", "[machine.Air]\nprofiles = []\nwallpapr = 1\n\n[settings]\nwallpaper = { source = \"system\", path = \"/x\" }\n\n[packages]\nformulas = [\"gh\"]\n\n[profile.dev.dock]\nleft = []\nmiddle = []\n\n[apps.Stats]\ndomain = \"eu.exelban.Stats\"\nrestart = true\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    for expected in [
        "machine.Air.wallpapr",
        "settings.wallpaper",
        "packages.formulas",
        "profile.dev.dock.middle",
        "apps.Stats.restart",
    ] {
        assert!(
            problems.iter().any(|p| p.starts_with(expected)),
            "{expected} missing in {problems:?}"
        );
    }
    let example =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/heimr.toml"))
            .unwrap();
    let doc: toml_edit::DocumentMut = example.parse().unwrap();
    assert!(
        commands::unknown_config_keys(&doc).is_empty(),
        "{:?}",
        commands::unknown_config_keys(&doc)
    );
}

#[test]
fn a_misspelled_machine_name_is_an_error() {
    let sys = setup_as("Air", "[machine.Air]\n\n[machine.Mini]\n");
    let err = Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        Some("Ari".into()),
        Some(PathBuf::from("/s.json")),
    )
    .err()
    .expect("a typo is an error");
    assert!(
        err.to_string().contains("no [machine.Ari] section"),
        "{err}"
    );
    assert!(Ctx::load(
        &sys,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/s.json"))
    )
    .is_ok());
    let pro = FakeSystem::new("Pro");
    pro.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    assert!(Ctx::load(
        &pro,
        Some(PathBuf::from("/repo")),
        None,
        Some(PathBuf::from("/s.json"))
    )
    .is_ok());
}

#[test]
fn check_resolves_every_machine() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.apps.Only.values]\nx = 1\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("Mini") && p.contains("Only")),
        "{problems:?}"
    );
}

#[test]
fn layer_names_must_not_be_empty() {
    use heimr::tomlutil::Layer;
    assert!(Layer::parse("machine:").is_err());
    assert!(Layer::parse("profile: ").is_err());
    assert!(Layer::parse("machine:Air").is_ok());
}

#[test]
fn duplicate_profiles_are_reported_and_harmless() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\nprofiles = [\"dev\", \"dev\"]\n\n[profile.dev]\n",
    );
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.chain().len(), 3);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("listed twice")),
        "{problems:?}"
    );
}

#[test]
fn check_flags_secrets_without_spaces_and_bare_app_store_names() {
    let sys = setup_as("Air", "[machine.Air]\n\n[packages]\nappstore = [\"Keynote\"]\n\n[defaults.\"dev.test\"]\napi_key=\"0123456789abcdefghij\"\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("looks like a secret")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("appstore entry")),
        "{problems:?}"
    );
}

#[test]
fn apply_refuses_a_repository_with_problems() {
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\nbogus = 1\n\n[defaults.\"dev.heimr.t\"]\nk = 1\n",
    );
    let (ctx, mut state) = load(&sys);
    let err = commands::apply(
        &ctx,
        &mut state,
        Some("defaults"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap_err();
    assert!(format!("{err:#}").contains("1 problem"), "{err:#}");
    assert!(
        !sys.calls().iter().any(|c| c.starts_with("defaults write")),
        "{:?}",
        sys.calls()
    );
}

#[test]
fn the_secret_check_looks_at_key_names_and_leaves_paths_alone() {
    let sys = setup_as("TestMac", 
        "[machine.TestMac]\n\n[wallpaper]\nsource = \"file\"\npath = \"files/wallpaper/secret-garden.jpg\"\n\n[defaults.\"dev.t\"]\nnote = \"my token collection 2026\"\n",
    );
    sys.add_file(
        Path::new("/repo/files/wallpaper/secret-garden.jpg"),
        b"\xff\xd8\xff\xe0",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        !problems.iter().any(|p| p.contains("looks like a secret")),
        "{problems:?}"
    );
    let sys = setup_as(
        "TestMac",
        "[machine.TestMac]\n\n[defaults.\"dev.t\"]\napi_token = \"abcdef0123456789abcdef\"\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("looks like a secret")),
        "{problems:?}"
    );
}

#[test]
fn a_key_under_manage_must_be_an_area() {
    let sys = setup_as("Air", "[machine.Air]\n\n[manage]\npackage = false\n");
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("manage.package: not an area")),
        "{problems:?}"
    );
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Air.manage]\npackages = false\ndock = false\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    assert!(
        !problems.iter().any(|p| p.contains("manage")),
        "{problems:?}"
    );
}

fn secrets(config: &str) -> Vec<String> {
    let sys = setup_as("Air", &format!("[machine.Air]\n\n{config}"));
    let (ctx, _) = load(&sys);
    commands::problems(&ctx)
        .unwrap()
        .into_iter()
        .filter(|p| p.contains("heimr.toml:"))
        .collect()
}

#[test]
fn a_token_in_a_url_and_a_webhook_are_secrets_and_a_marked_line_is_not() {
    let found =
        secrets("[tap]\nname = \"me/mac\"\nurl = \"https://ghp_abc@github.com/me/mac.git\"\n");
    assert!(
        found
            .iter()
            .any(|p| p.contains("heimr.toml:5: holds a user name or token inside a URL")),
        "{found:?}"
    );
    let found =
        secrets("[tap]\nname = \"me/mac\"\nurl = \"ssh://git@git.example.org/me/mac.git\"\n");
    assert!(
        found.is_empty(),
        "the user name in an SSH address is not a secret: {found:?}"
    );
    let hint = "[defaults.\"dev.t\"]\npasswordHintText = \"only a longer hint text\"";
    let found = secrets(&format!("{hint}\n"));
    assert!(
        found.iter().any(|p| p.contains("looks like a secret")
            && p.contains("end the line with # heimr: not a secret")),
        "{found:?}"
    );
    let found = secrets(&format!("{hint} # heimr: not a secret\n"));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_file_of_logins_among_the_managed_files_is_named() {
    let sys = setup_as("Air", "[machine.Air]\n");
    sys.add_file(Path::new("/repo/files/home/.netrc"), b"machine x login y\n");
    sys.add_file(
        Path::new("/repo/files/home/.npmrc"),
        b"registry=https://r\n",
    );
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap();
    assert!(
        found
            .iter()
            .any(|p| p.contains(".netrc holds logins for servers")),
        "{found:?}"
    );
    assert!(!found.iter().any(|p| p.contains(".npmrc")), "{found:?}");
}

fn notes(config: &str) -> Vec<String> {
    let sys = setup_as("Air", config);
    let (ctx, _) = load(&sys);
    commands::config_notes(&ctx)
}

#[test]
fn notes_name_exclusions_that_exclude_nothing() {
    let found = notes(
        "[packages]\nformulae = [\"jq\", \"-wget\"]\nappstore = [{ name = \"Xcode\", id = 497799835 }]\n\n[machine.Air]\n\n[machine.Air.packages]\nformulae = [\"-jq\", \"-nothere\", \"htop\", \"-htop\"]\nappstore = [\"-xcode\"]\n",
    );
    let has = |text: &str| found.iter().any(|n| n.contains(text));
    assert!(has("shared: formulae -wget has no effect"), "{found:?}");
    assert!(
        has("machine:Air: formulae -nothere excludes nothing"),
        "{found:?}"
    );
    assert!(
        has("machine:Air: formulae lists htop and -htop"),
        "{found:?}"
    );
    assert!(
        has("appstore -xcode excludes nothing, no layer lists xcode (the repo lists Xcode"),
        "{found:?}"
    );
    assert!(
        !has("-jq"),
        "an exclusion that removes a listed formula gets no note: {found:?}"
    );
    assert_eq!(found.len(), 4, "{found:?}");
}

#[test]
fn notes_name_versions_missing_taps_and_keys_managed_twice() {
    let found = notes(
        "[tap]\nname = \"me/mac\"\nurl = \"https://example/x.git\"\n\n[packages]\ntaps = [\"Known/Tap\"]\nformulae = [\"acme/tools/foo\", \"known/tap/bar\"]\ncasks = [\"me/mac/nova@12\"]\nnpm = [\"typescript@5.4\", \"@angular/cli\"]\n\n[defaults.NSGlobalDomain]\nAppleInterfaceStyle = \"Dark\"\nAppleShowAllExtensions = true\n\n[defaults.\"eu.exelban.Stats\"]\nCPU_state = true\n\n[apps.stats]\ndomain = \"eu.exelban.Stats\"\n\n[apps.stats.values]\nCPU_state = true\n\n[machine.Air]\n",
    );
    let has = |text: &str| found.iter().any(|n| n.contains(text));
    assert!(
        has("npm typescript@5.4 carries a version") && has("List it as typescript"),
        "{found:?}"
    );
    assert!(
        has("formula acme/tools/foo comes from the tap acme/tools, which no layer lists"),
        "{found:?}"
    );
    assert!(
        has("AppleInterfaceStyle is the key behind [appearance] dark"),
        "{found:?}"
    );
    assert!(
        has("eu.exelban.Stats CPU_state is also set under [apps.stats.values]"),
        "{found:?}"
    );
    assert_eq!(found.len(), 4, "{found:?}");
    assert_eq!(
        commands::tool_version(heimr::areas::packages::PackageKind::Npm, "@angular/cli@17"),
        Some("@angular/cli")
    );
    assert_eq!(
        commands::tool_version(heimr::areas::packages::PackageKind::Npm, "über@2"),
        Some("über")
    );
    assert_eq!(
        commands::tool_version(heimr::areas::packages::PackageKind::Cargo, "ü"),
        None
    );
}

#[test]
fn a_notification_address_that_works_like_a_password_is_named() {
    let found = notes(
        "[machine.Air]\n\n[automation.notify]\nwebhook = \"https://hooks.slack.com/services/T0/B0/abc\"\nntfy = \"https://ntfy.sh/mine\"\n",
    );
    assert!(
        found.len() == 1
            && found[0]
                .contains("[automation.notify] webhook is an address that works like a password"),
        "{found:?}"
    );
}

#[test]
fn dark_together_with_auto_switch_is_named() {
    let found = notes("[machine.Air]\n\n[appearance]\ndark = true\n\n[machine.Air.appearance]\nauto_switch = true\n");
    assert!(
        found.len() == 1
            && found[0]
                .contains("machine Air: [appearance] sets dark = true and auto_switch = true"),
        "{found:?}"
    );
    let found = notes("[machine.Air]\n\n[appearance]\ndark = true\nauto_switch = false\n");
    assert!(found.is_empty(), "{found:?}");
    let found = notes("[machine.Air]\n\n[appearance]\ndark = false\nauto_switch = true\n");
    assert!(
        found
            .iter()
            .any(|n| n.contains("sets dark = false and auto_switch = true")),
        "{found:?}"
    );
}

#[test]
fn values_and_a_whole_file_for_one_domain_are_named() {
    let found = notes("[machine.Air]\n\n[defaults.\"com.foo\"]\nk = 1\n\n[defaults_whole]\n\"com.foo\" = \"files/defaults/com.foo.plist\"\n");
    assert!(
        found.iter().any(|n| n.contains(
            "com.foo has a whole file under [defaults_whole] and also values under [defaults]"
        )),
        "{found:?}"
    );
}

#[test]
fn a_type_error_names_its_key_and_its_line() {
    let said = |text: &str| format!("{:#}", heimr::config::Config::parse(text).unwrap_err());
    let shared = said("[defaults.NSGlobalDomain]\nKeyRepeat = 2\n\n[packages]\n\nformulae = 5\n");
    assert!(
        shared.contains("line 6, column 12, packages.formulae: invalid type"),
        "{shared}"
    );
    let machine = said("[machine.Studio]\n\n[machine.Studio.packages]\nformulae = 5\n");
    assert!(
        machine.contains("line 4, column 12, machine.Studio.packages.formulae"),
        "{machine}"
    );
    let profile = said("[profile.w.files]\nmode = 5\n");
    assert!(
        profile.contains("line 2, column 8, profile.w.files.mode"),
        "{profile}"
    );
    let quoted = said("[defaults.\"com.apple.dock\"]\ntilesize = 1\n\n[dock]\nleft = \"Safari\"\n");
    assert!(quoted.contains("line 5, column 8, dock.left"), "{quoted}");
    let syntax = said("[defaults\n");
    assert!(syntax.contains("TOML parse error at line 1"), "{syntax}");
}

#[test]
fn an_app_appearance_or_reset_next_to_a_whole_file_is_named_too() {
    let found = notes("[machine.Air]\n\n[apps.Foo]\ndomain = \"com.foo\"\n\n[apps.Foo.values]\nk = 1\n\n[appearance]\ndark = true\n\n[defaults_reset]\n\"com.bar\" = [\"x\"]\n\n[defaults_whole]\n\"com.foo\" = \"files/defaults/com.foo.plist\"\nNSGlobalDomain = \"files/defaults/g.plist\"\n\"com.bar\" = \"files/defaults/com.bar.plist\"\n");
    let has = |t: &str| found.iter().any(|n| n.contains(t));
    assert!(
        has("com.foo has a whole file under [defaults_whole] and also values under [apps.Foo]"),
        "{found:?}"
    );
    assert!(
        has("NSGlobalDomain has a whole file under [defaults_whole] and also [appearance]"),
        "{found:?}"
    );
    assert!(
        has("com.bar has a whole file under [defaults_whole] and also keys under [defaults_reset]"),
        "{found:?}"
    );
}

#[test]
fn a_whole_file_next_to_an_area_that_writes_its_domain_is_named() {
    let found = notes("[machine.Air]\n\n[dock]\nleft = [\"Safari\"]\n\n[menubar]\nhide_extras = [\"Clock\"]\n\n[terminal]\nplist = \"files/defaults/com.apple.Terminal.plist\"\n\n[defaults.\"-g\"]\nKeyRepeat = 2\n\n[defaults_whole]\n\"com.apple.dock\" = \"files/defaults/dock.plist\"\n\"com.apple.systemuiserver\" = \"files/defaults/ui.plist\"\n\"com.apple.Terminal\" = \"files/defaults/t.plist\"\nNSGlobalDomain = \"files/defaults/g.plist\"\n");
    let has = |t: &str| found.iter().any(|n| n.contains(t));
    for line in [
        "com.apple.dock has a whole file under [defaults_whole] and also [dock]",
        "com.apple.systemuiserver has a whole file under [defaults_whole] and also [menubar]",
        "com.apple.Terminal has a whole file under [defaults_whole] and also [terminal]",
        "NSGlobalDomain has a whole file under [defaults_whole] and also values under [defaults]",
    ] {
        assert!(has(line), "{line}: {found:?}");
    }
}

#[test]
fn every_example_configuration_passes_check_on_each_of_its_macs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut seen = 0;
    for dir in std::fs::read_dir(&root).unwrap().flatten() {
        let Ok(config) = std::fs::read_to_string(dir.path().join("heimr.toml")) else {
            continue;
        };
        let doc: toml_edit::DocumentMut = config.parse().unwrap();
        for (machine, _) in doc["machine"].as_table().unwrap() {
            let home = std::env::temp_dir().join(format!("heimr-example-{}", std::process::id()));
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
                .arg("--repo")
                .arg(dir.path())
                .args(["--machine", machine, "check"])
                .arg("--state")
                .arg(home.join("state.json"))
                .env("HEIMR_HOME", &home)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            let name = dir.file_name();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name:?} on {machine}: {said}");
            seen += 1;
        }
    }
    assert!(seen >= 9, "only {seen} examples were checked");
}
