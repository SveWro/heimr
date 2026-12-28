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
fn a_config_too_large_to_be_meant_is_refused_before_parsing() {
    let mut text = String::from("[machine.Air]\n\n[defaults.\"dev.big\"]\n");
    for i in 0..250_000 {
        text.push_str(&format!("k{i} = {i}\n"));
    }
    assert!(text.len() > 2 * 1024 * 1024);
    let Err(e) = heimr::config::Config::parse(&text) else {
        panic!("a config this large was taken");
    };
    assert!(format!("{e:#}").contains("larger than"), "{e:#}");
    assert!(heimr::config::Config::parse("[machine.Air]\n").is_ok());
}

#[test]
fn names_that_share_a_folder_in_the_repository_are_reported() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.air]\n\n[profile.\"a/b\"]\n\n[profile.a-b]\n\n[profile.c]\n",
    );
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    let shared: Vec<&String> = problems
        .iter()
        .filter(|p| p.contains("share the folder"))
        .collect();
    assert_eq!(shared.len(), 2, "{problems:?}");
    assert!(
        shared.iter().any(|p| p.contains("profiles/a-b")),
        "{shared:?}"
    );
    assert!(shared.iter().any(|p| p.contains("machines/")), "{shared:?}");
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
    for address in [
        "HTTPS://ghp_abc@example.org/me/mac.git",
        "git://me:pw@example.org/me/mac.git",
        "ftp://me:pw@example.org/me/mac.git",
        "https://example.org/me/mac.git?private_token=k3-long-one",
        "https://example.org?a=1&Access_Token=k3-long-one#top",
        "https://example.org/#access_token=k3-long-one&state=1",
        "https://example.org/#/login?api_key=k3-long-one",
        "https://example.org/hook?sig=k3%2Flong%2Fone",
        "https://example.org/hook?password=k3$long%long{one",
        "db://me:pa,ss@example.org/x",
    ] {
        let found = secrets(&format!("[tap]\nname = \"me/mac\"\nurl = \"{address}\"\n"));
        let told = |p: &String| p.contains("holds a user name or token inside a URL");
        assert!(found.iter().any(told), "{address}: {found:?}");
    }
    for value in [
        "smb://sven@nas/share",
        "git+ssh://git@example.org/me/mac.git",
        "https://example.org/list?sort=name&page=2",
        "https://example.org/a?show_password=false",
        "https://example.org/a?show_password=k3-long-one",
        "https://example.org/a?max_tokens=100",
        "https://example.org/a?tokenize=1&password_reset=1",
        "https://example.org/a?token=",
        "https://example.org/a?token",
        "https://example.org/a?token=%s",
        "https://example.org/a?token=%s-and-more",
        "https://example.org/a?token={my_token}",
        "https://example.org/a?token=$MY_TOKEN",
        "https://example.org/a?token=1234567890",
        "https://example.org/a?token=short",
        "https://example.org/a?key=product-list&auth=required-here",
        "x-callback://a?secretary=me",
        "x-callback://a?secretary=me-and-more",
        "socks5://127.0.0.1:1080,b@c",
        "mailto://me:a@b",
        "https://example.org#me@home",
        "db://me:$PASSWORD@example.org/x",
        "db://me:${PASSWORD}@example.org/x",
    ] {
        let found = secrets(&format!("[defaults.\"dev.t\"]\nplace = \"{value}\"\n"));
        assert!(found.is_empty(), "{value}: {found:?}");
    }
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
fn a_token_is_found_by_its_form_under_any_key() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    for (settings, line) in [
        (format!("login = \"{token}\"\n"), 4),
        (format!("\"{token}\" = true\n"), 4),
        (format!("used = [\"a\", \"{token}\"]\n"), 4),
        (format!("used = [\n  \"a\",\n  \"{token}\",\n]\n"), 6),
        (format!("web = {{ user = \"me\", key = \"{token}\" }}\n"), 4),
        (format!("# earlier = \"{token}\"\n"), 4),
    ] {
        let config = format!("[defaults.\"org.example.tool\"]\n{settings}");
        let found = secrets(&config);
        assert_eq!(found.len(), 1, "{config}{found:?}");
        let said = format!("heimr.toml:{line}: holds what looks like a GitHub token; if that is a false alarm, end the line with # heimr: not a secret");
        assert_eq!(found[0], said, "{config}");
    }
    let marked = format!("[defaults.x]\nlogin = \"{token}\" # heimr: not a secret\n");
    assert!(secrets(&marked).is_empty());
    let harmless = "[defaults.x]\nlogin = \"ghp_short\"\nother = \"xghp_\"\n";
    assert!(secrets(harmless).is_empty());
}

#[test]
fn a_text_over_several_lines_is_marked_after_its_closing_quotes() {
    let mark = "# heimr: not a secret";
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let command = "export MY_TOKEN=$(security find-generic-password -s x -w)";
    for quotes in ["\"\"\"", "'''"] {
        for (text, end, line) in [
            (format!("\n{command}\n"), "", Some(5)),
            (format!("\n{command}\n"), mark, None),
            (format!("\n{command} {mark}\n"), "", Some(5)),
            (format!("{token}\nmore\n"), "", Some(4)),
            (format!("{token}\n# \"it\" isn't \"\" over\n"), mark, None),
            (format!("one\ntwo {token}"), "", Some(5)),
            (format!("one\ntwo {token}{}", &quotes[..1]), mark, None),
            (format!("one\n{token} {mark}\n"), "", Some(5)),
        ] {
            let run = format!("run = {quotes}{text}{quotes} {end}\n");
            let config = format!("[defaults.x]\n{run}last = \"{token}\" {mark}\n");
            let found = secrets(&config);
            assert_eq!(
                found.len(),
                usize::from(line.is_some()),
                "{config}{found:?}"
            );
            let Some(line) = line else { continue };
            assert!(found[0].starts_with(&format!("heimr.toml:{line}: ")));
            let way = format!("if that is a false alarm, write {mark} after the closing {quotes}");
            assert!(found[0].ends_with(&way), "{found:?}");
        }
    }
    for line in [
        format!("login = \"{token} {mark}\""),
        format!("login = '{token} \\' # it's one"),
        format!("web = [\"a \\\" {mark}\", \"{token}\"]"),
        format!("run = \"\"\"a\"\"\"\nlogin = \"{token}\""),
    ] {
        let found = secrets(&format!("[defaults.x]\n{line}\n"));
        let way = format!("if that is a false alarm, end the line with {mark}");
        assert!(
            found.len() == 1 && found[0].ends_with(&way),
            "{line} {found:?}"
        );
        assert!(secrets(&format!("[defaults.x]\n{line} {mark}\n")).is_empty());
    }
}

#[test]
fn a_mark_covers_only_the_last_text_over_several_lines() {
    let mark = "# heimr: not a secret";
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let after = format!("write {mark} after the closing \"\"\"");
    let alone = format!("write the value on a line of its own and end that line with {mark}");
    let one = format!("\"\"\"\n{token}\n\"\"\"");
    for (run, found_at) in [
        (format!("run = [{one}, {one}] {mark}"), vec![(3, &after)]),
        (format!("run = [{one}, {mark}\n{one}] {mark}"), vec![]),
        (format!("run = [{one}, {mark}\n{one}]"), vec![(6, &after)]),
        (
            format!("run = [\"\"\"\n{token}\"\"\", {one}] {mark}"),
            vec![(3, &after)],
        ),
        (
            format!("web = {{ key = \"{token}\", run = {one} }} {mark}"),
            vec![(2, &alone)],
        ),
        (
            format!("web = {{ key = \"{token}\", run = {one} }}"),
            vec![(2, &alone), (3, &after)],
        ),
        (
            format!("run = \"\"\"{token}\n{token}\n{token}\"\"\" {mark}"),
            vec![],
        ),
        (
            format!("run = [{one}, \"\"\"x\"\"\", \"{token}\"] {mark}"),
            vec![],
        ),
    ] {
        let found = secrets(&format!("[defaults.x]\n{run}\n"));
        let wanted = found_at.iter().map(|(line, way)| {
            let why = "holds what looks like a GitHub token";
            format!(
                "heimr.toml:{}: {why}; if that is a false alarm, {way}",
                line + 2
            )
        });
        assert_eq!(found, wanted.collect::<Vec<_>>(), "{run}");
    }
}

#[test]
fn a_key_in_the_files_folder_of_another_mac_is_found() {
    for (dir, place) in [
        ("[machine.Air.files]", "files/home/k"),
        ("[machine.Air.files]", "files/machines/Mini/k"),
        ("[machine.Air.files]", "dot/machines/Air/k"),
        ("[machine.Mini.files]", "dot/home/k"),
        ("[profile.dev.files]", "dot/profiles/dev/k"),
    ] {
        let sys = setup_as(
            "Air",
            &format!(
                "[machine.Air]\n\n[machine.Mini]\n\n[profile.dev]\n\n{dir}\ndir = \"dot/home\"\n"
            ),
        );
        let at = format!("/repo/{place}");
        sys.add_file(Path::new(&at), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
        let (ctx, _) = load(&sys);
        let found = commands::problems(&ctx).unwrap();
        assert_eq!(
            found,
            [format!(
                "files: {at} looks like a private key; take it out of the repository"
            )],
            "{dir} {place}"
        );
    }
}

#[test]
fn a_key_that_two_files_dirs_lead_to_is_one_problem() {
    for (dir, place) in [
        ("files/air", "files/machines/Mini/k"),
        ("files/air", "files/profiles/dev/k"),
        ("Files/air", "files/profiles/dev/k"),
        ("files/home/sub", "files/home/sub/k"),
    ] {
        for name in ["Air", "Mini"] {
            let sys = setup_as(
                name,
                &format!("[machine.Air]\nprofiles = [\"dev\"]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.dev]\n\n[machine.Air.files]\ndir = \"{dir}\"\n"),
            );
            let at = format!("/repo/{place}");
            sys.add_file(Path::new(&at), b"-----BEGIN OPENSSH PRIVATE KEY-----\n");
            let (ctx, _) = load(&sys);
            assert_eq!(
                commands::problems(&ctx).unwrap(),
                [format!(
                    "files: {at} looks like a private key; take it out of the repository"
                )],
                "{name} {dir} {place}"
            );
        }
    }
}

#[test]
fn a_files_dir_that_no_mac_reads_is_no_problem() {
    let config = |machines: &str| {
        format!("[terminal]\nplist = \"files/home/t.plist\"\n\n[profile.all.files]\ndir = \"dot\"\n\n{machines}")
    };
    let all = "profiles = [\"all\"]\n\n";
    for (machines, expected) in [
        (format!("[machine.Air]\n{all}[machine.Mini]\n{all}"), None),
        (
            format!("[machine.Air]\n{all}[machine.Desk]\ncontrol = true\n"),
            None,
        ),
        (
            format!("[machine.Air]\n{all}[machine.Mini]\n"),
            Some("files.dir \"files/home\" of Mini contains files/home/t.plist"),
        ),
        (
            String::new(),
            Some("files.dir \"files/home\" contains files/home/t.plist"),
        ),
    ] {
        let sys = setup_as("Air", &config(&machines));
        sys.add_file(
            Path::new("/repo/files/home/t.plist"),
            &crate::support::xml(&crate::support::dict(&[("a", crate::support::int(1))])),
        );
        let (ctx, _) = load(&sys);
        let found = commands::problems(&ctx).unwrap();
        assert_eq!(
            found.len(),
            usize::from(expected.is_some()),
            "{machines}: {found:?}"
        );
        if let Some(text) = expected {
            assert!(found[0].starts_with(text), "{machines}: {found:?}");
        }
    }
}

#[test]
fn a_files_dir_of_any_layer_is_checked_on_every_mac() {
    for (dir, why) in [
        (".", "would mirror the whole repository"),
        ("./.", "would mirror the whole repository"),
        ("././", "would mirror the whole repository"),
        ("files", "would mirror the whole repository"),
        ("../x", "is not a folder inside the repository"),
        (".git/x", "lies in .git"),
    ] {
        let sys = setup_as(
            "Air",
            &format!("[machine.Air]\n\n[machine.Mini]\nprofiles = [\"dev\"]\n\n[profile.dev.files]\ndir = \"{dir}\"\n"),
        );
        sys.add_file(Path::new("/repo/files/home/.zshrc"), b"z\n");
        let (ctx, _) = load(&sys);
        let found = commands::problems(&ctx).unwrap();
        assert!(
            found.len() == 1
                && found[0].starts_with(&format!("profile:dev: files.dir {dir:?}"))
                && found[0].contains(why),
            "{dir}: {found:?}"
        );
    }
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.files]\ndir = \"dot/home\"\n\n[defaults_whole]\n\"dev.x\" = \"dot/home/x.plist\"\n",
    );
    sys.add_file(
        Path::new("/repo/dot/home/x.plist"),
        &crate::support::xml(&crate::support::dict(&[("a", crate::support::int(1))])),
    );
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap();
    assert!(
        found.len() == 1
            && found[0].contains("files.dir \"dot/home\" of Mini contains dot/home/x.plist"),
        "{found:?}"
    );
}

#[test]
fn a_key_in_the_whole_domain_of_another_mac_is_a_problem_here_too() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.defaults_whole]\n\"dev.x\" = \"p/x.plist\"\n",
    );
    let key = plist::Value::String("-----BEGIN OPENSSH PRIVATE KEY-----".into());
    let plist = crate::support::xml(&crate::support::dict(&[("a", key)]));
    sys.add_file(Path::new("/repo/p/x.plist"), &plist);
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap();
    assert_eq!(
        found,
        ["machine:Mini: defaults_whole dev.x: p/x.plist looks like a private key; take dev.x out of [defaults_whole] and the file out of the repository"]
    );
}

#[test]
fn a_token_in_the_terminal_profile_of_another_mac_is_a_problem_here_too() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[machine.Mini.terminal]\nplist = \"term/work.terminal\"\n",
    );
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let command = plist::Value::String(format!("TOKEN={token} zsh"));
    let plist = crate::support::xml(&crate::support::dict(&[("CommandString", command)]));
    sys.add_file(Path::new("/repo/term/work.terminal"), &plist);
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap();
    assert_eq!(
        found,
        ["machine:Mini: terminal plist term/work.terminal holds what looks like a GitHub token; take it out of the file, or take [terminal] out of heimr.toml and the file out of the repository"]
    );
}

#[test]
fn a_plist_behind_a_link_in_the_repository_is_a_problem() {
    let sys = setup_as(
        "Air",
        "[machine.Air]\n\n[terminal]\nplist = \"lnk/t.plist\"\n\n[defaults_whole]\n\"dev.x\" = \"lnk/x.plist\"\n",
    );
    let plist = crate::support::xml(&crate::support::dict(&[("a", crate::support::int(1))]));
    sys.add_dir_link(Path::new("/repo/lnk"), Path::new("/elsewhere"));
    sys.add_file(Path::new("/elsewhere/t.plist"), &plist);
    sys.add_file(Path::new("/elsewhere/x.plist"), &plist);
    let (ctx, _) = load(&sys);
    let found = commands::problems(&ctx).unwrap();
    assert_eq!(found.len(), 2, "{found:?}");
    for (at, name) in [
        "terminal plist lnk/t.plist",
        "defaults_whole dev.x: lnk/x.plist",
    ]
    .iter()
    .enumerate()
    {
        assert!(
            found[at].contains(&format!("{name} lies behind the symbolic link /repo/lnk")),
            "{found:?}"
        );
    }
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
fn notes_name_an_interval_the_agent_does_not_keep() {
    for (interval, named) in [(0, true), (10, true), (59, true), (60, false)] {
        let config = format!("[machine.Air]\n\n[automation]\ninterval = {interval}\n");
        let why = format!(
            "[automation] interval = {interval} is below 60, and the agent runs every 60 seconds then"
        );
        assert_eq!(notes(&config).contains(&why), named, "{interval}");
    }
}

#[test]
fn notes_name_a_menu_extra_in_both_lists() {
    let config = "[machine.Air.menubar]\nhide_extras = [\"VPN\", \"Clock\"]\nshow_extras = [\"TimeMachine\", \"VPN\"]\n\n[menubar]\nhide_extras = [\"TimeMachine\"]\n";
    let found = notes(config);
    let why = "machine:Air: menubar VPN is in both hide_extras and show_extras, so heimr shows it; keep it in one of the two";
    assert_eq!(found, [why]);
    let sys = setup_as("Air", config);
    let (ctx, _) = load(&sys);
    assert_eq!(ctx.desired.show_extras, ["TimeMachine", "VPN"]);
    assert_eq!(ctx.desired.hide_extras, ["Clock"]);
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
fn a_package_listed_and_excluded_in_shared_is_named_as_that() {
    let found = notes("[packages]\nformulae = [\"jq\", \"-JQ\"]\n\n[machine.Air]\n");
    assert_eq!(
        found,
        ["shared: formulae lists JQ and -JQ; the later of the two wins"]
    );
}

#[test]
fn an_exclusion_with_a_version_is_told_to_stay_an_exclusion() {
    let found = notes(
        "[packages]\nnpm = [\"typescript\"]\n\n[machine.Air.packages]\nnpm = [\"-typescript@5.4\"]\n",
    );
    let note = found
        .iter()
        .find(|n| n.contains("carries a version"))
        .unwrap_or_else(|| panic!("{found:?}"));
    assert!(
        note.ends_with("Write it as -typescript") && !note.contains("List it as"),
        "{note}"
    );
}

#[test]
fn a_files_dir_outside_shared_is_explained() {
    let found = notes(
        "[machine.Air]\n\n[machine.Air.files]\ndir = \"dot/home\"\n\n[machine.Mini.files]\ndir = \"files/home/\"\n",
    );
    assert!(
        found.len() == 1
            && found[0]
                .starts_with("machine:Air: files.dir \"dot/home\" moves the shared files as well"),
        "{found:?}"
    );
    assert!(notes("[machine.Air]\n\n[files]\ndir = \"dot/home\"\n").is_empty());
}

#[test]
fn an_exclusion_in_another_spelling_that_works_gets_no_note() {
    let found = notes(
        "[packages]\nformulae = [\"jq\"]\nuv = [\"foo-bar\"]\nnpm = [\"left\"]\n\n[machine.Air.packages]\nformulae = [\"-JQ\"]\nuv = [\"-foo_bar\"]\nnpm = [\"-Left\"]\n",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("npm -Left excludes nothing"), "{found:?}");
}

#[test]
fn notes_name_a_reset_that_the_values_of_an_app_undo() {
    let keeper = "[apps.Keeper]\ndomain = \"dev.keeper\"\n\n[apps.Keeper.values]\nmode = 1\n\n[machine.Air]\n\n";
    let reset = "defaults_reset]\n\"dev.keeper\"";
    for (config, count) in [
        (format!("{keeper}[{reset} = [\"mode\"]\n"), 1),
        (format!("{keeper}[machine.Air.{reset} = [\"mode\"]\n"), 1),
        (format!("{keeper}[{reset} = [\"size\"]\n"), 0),
        (
            format!("{keeper}[{reset} = [\"mode\"]\n\n[machine.Air.{reset} = [\"-mode\"]\n"),
            0,
        ),
    ] {
        let found = notes(&config);
        assert_eq!(found.len(), count, "{config}\n{found:?}");
        assert!(
            found
                .iter()
                .all(|n| n.contains("dev.keeper mode is also set under [apps.Keeper.values]")),
            "{found:?}"
        );
    }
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
fn a_value_an_area_writes_as_well_is_named() {
    let found = notes("[machine.Air]\n\n[dock]\nleft = [\"Safari\"]\n\n[menubar]\nhide_extras = [\"Clock\"]\n\n[terminal]\nplist = \"files/defaults/t.plist\"\n\n[defaults.\"com.apple.dock\"]\npersistent-apps = []\npersistent-others = []\ntilesize = 40\n\n[defaults_reset]\n\"com.apple.systemuiserver\" = [\"menuExtras\"]\n\n[defaults.\"com.apple.Terminal\"]\n\"Window Settings\" = {}\nSecureKeyboardEntry = true\n");
    let named = |key: &str, section: &str| {
        let line = format!("{key} is managed by {section} as well");
        found.iter().any(|n| n.contains(&line))
    };
    assert!(
        named("com.apple.dock persistent-apps", "[dock]"),
        "{found:?}"
    );
    assert!(named("menuExtras", "[menubar]"), "{found:?}");
    assert!(named("Window Settings", "[terminal]"), "{found:?}");
    assert!(!named("persistent-others", "[dock]"), "{found:?}");
    assert!(!named("tilesize", "[dock]"), "{found:?}");
    assert!(!named("SecureKeyboardEntry", "[terminal]"), "{found:?}");
}

#[test]
fn every_example_configuration_passes_check_on_each_of_its_macs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples");
    let mut seen = 0;
    let folders = std::fs::read_dir(&root).unwrap().flatten();
    for dir in folders.map(|f| f.path()).chain([root.clone()]) {
        let Ok(config) = std::fs::read_to_string(dir.join("heimr.toml")) else {
            continue;
        };
        let doc: toml_edit::DocumentMut = config.parse().unwrap();
        for (machine, _) in doc["machine"].as_table().unwrap() {
            let home = std::env::temp_dir().join(format!("heimr-example-{}", std::process::id()));
            let out = std::process::Command::new(env!("CARGO_BIN_EXE_heimr"))
                .arg("--repo")
                .arg(&dir)
                .args(["--machine", machine, "check"])
                .arg("--state")
                .arg(home.join("state.json"))
                .env("HEIMR_HOME", &home)
                .env("NO_COLOR", "1")
                .output()
                .unwrap();
            let name = dir.display();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{name} on {machine}: {said}");
            seen += 1;
        }
    }
    assert!(seen >= 11, "only {seen} examples were checked");
}

#[test]
fn a_name_whose_folder_belongs_to_git_is_reported() {
    let config = "[machine.Air]\n\n[machine.\".Git\"]\n\n[profile.\".git\"]\n";
    let sys = setup_as("Air", config);
    let (ctx, _) = load(&sys);
    let problems = commands::problems(&ctx).unwrap();
    let found = problems.iter().filter(|p| p.contains("belongs to Git"));
    assert_eq!(found.count(), 2, "{problems:?}");
}

#[test]
fn check_names_a_file_and_a_folder_of_the_same_name() {
    let config = "[machine.Air]\nprofiles = [\"work\"]\n\n[machine.Mini]\n\n[profile.work]\n";
    for (below, clashes) in [
        ("machines/Air/conf/x", true),
        ("machines/Air/Conf/deep/x", true),
        ("machines/Air/conference/x", false),
        ("machines/Air/conf", false),
        ("profiles/work/conf/x", true),
    ] {
        let sys = setup_as("Air", config);
        sys.add_file(Path::new("/repo/files/home/conf"), b"a\n");
        sys.add_file(&Path::new("/repo/files").join(below), b"a\n");
        let (ctx, _) = load(&sys);
        let found = commands::problems(&ctx).unwrap();
        let why = format!("files/home/conf is a file, and files/{below} lies in a folder of the same name; Air cannot have both");
        assert_eq!(found.iter().any(|p| p.contains(&why)), clashes, "{found:?}");
        assert_eq!(found.len(), usize::from(clashes), "{found:?}");
    }
    let sys = setup_as("Air", config);
    sys.add_file(Path::new("/repo/files/machines/Mini/conf"), b"a\n");
    sys.add_file(Path::new("/repo/files/machines/Air/conf/x"), b"a\n");
    let (ctx, _) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
}

#[test]
fn a_file_and_a_folder_of_the_same_name_stop_only_the_macs_they_reach() {
    let clash = "files/machines/Mini/conf/x lies in a folder of the same name; Mini cannot";
    for (mini, on, problems, notes) in [
        ("", "Mini", 1, 0),
        ("", "Air", 0, 1),
        ("manage = { files = false }", "Mini", 0, 0),
        ("manage = { files = false }", "Air", 0, 0),
        ("manage = { files = true }", "Air", 0, 1),
        ("control = true", "Air", 0, 0),
        ("control = true", "Mini", 0, 0),
    ] {
        let config = format!("[machine.Air]\n\n[machine.Mini]\n{mini}\n");
        let sys = setup_as(on, &config);
        sys.add_file(Path::new("/repo/files/home/conf"), b"a\n");
        sys.add_file(Path::new("/repo/files/machines/Mini/conf/x"), b"a\n");
        let (ctx, _) = load(&sys);
        let count = |found: Vec<String>| found.iter().filter(|p| p.contains(clash)).count();
        let stops = commands::problems(&ctx).unwrap();
        assert_eq!(stops.len(), problems, "{mini} on {on}: {stops:?}");
        assert_eq!(count(stops), problems, "{mini} on {on}");
        let told = commands::config_notes(&ctx);
        assert_eq!(count(told), notes, "{mini} on {on}");
    }
}
