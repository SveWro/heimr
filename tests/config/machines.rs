use crate::support::{child, load, load_as, printed, setup_as, text};
use heimr::ctx::Ctx;
use heimr::fake::FakeSystem;
use heimr::machines::{self, Add, Remove, Rename};
use heimr::state::{Claim, Reader, State};
use heimr::system::System;
use heimr::{agent, commands, power, remote};
use std::path::{Path, PathBuf};

const HOUSE: &str = "# all of us\n[defaults.\"dev.t\"]\nk = 1\n\n# the big one\n[machine.Desk] # by the window\nprofiles = [\"office\"] # for now\n\n# loud\n[machine.Desk.defaults.\"dev.t\"]\nk = 2\nonly = \"desk\"\n\n[machine.\"Anna's Air\"]\nssh = \"anna@air\"\n\n[machine.Mini]\n\n[profile.office]\nssh = \"me@{machine}.local\"\n\n[profile.office.defaults.\"dev.t\"]\nk = 3\n";

fn rename(ctx: &Ctx, old: &str, new: &str) -> anyhow::Result<i32> {
    let yes = true;
    machines::rename(
        ctx,
        &Rename {
            old,
            new,
            yes,
            follow: false,
        },
    )
}

fn remove(ctx: &Ctx, name: &str) -> anyhow::Result<i32> {
    let remove = Remove {
        name,
        yes: true,
        trust_is_gone: false,
    };
    machines::remove(ctx, &remove)
}

fn add(ctx: &Ctx, name: &str, profiles: &[&str], ssh: Option<&str>) -> anyhow::Result<i32> {
    let profiles: Vec<String> = profiles.iter().map(|p| p.to_string()).collect();
    let profiles = &profiles;
    machines::add(
        ctx,
        &Add {
            name,
            profiles,
            ssh,
        },
    )
}

fn message(result: anyhow::Result<i32>) -> String {
    match result {
        Ok(code) => format!("no error, exit {code}"),
        Err(e) => format!("{e:#}"),
    }
}

fn house(me: &str) -> FakeSystem {
    let sys = setup_as(me, HOUSE);
    sys.add_file(Path::new("/repo/files/machines/Desk/.vimrc"), b"desk\n");
    sys.add_file(Path::new("/repo/files/machines/Desk/.config/a"), b"a\n");
    sys.add_file(Path::new("/repo/files/machines/Mini/.vimrc"), b"mini\n");
    sys
}

fn remembered(sys: &FakeSystem, by: &str) {
    let reader = Reader {
        machine: by.to_string(),
        earlier: None,
        set_up: None,
        only_reads: false,
        claim: Claim::Always,
    };
    let mut state = State::load_as_owner(sys, Path::new("/state.json"), reader).unwrap();
    state.set("defaults/dev.t/k", "i:2".into());
    state.save(sys).unwrap();
}

fn owner(sys: &FakeSystem) -> Option<String> {
    let state = State::load(sys, Path::new("/state.json")).unwrap();
    state.owner().map(String::from)
}

fn as_itself(sys: &FakeSystem) -> Ctx<'_> {
    let repo = Some(PathBuf::from("/repo"));
    let state = Some(PathBuf::from("/state.json"));
    Ctx::load_with(sys, repo, None, state, true).unwrap()
}

#[test]
fn a_new_mac_gets_a_section_and_the_rest_of_the_file_stays() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    let code = add(&ctx, "Büro 2", &["office", "office"], Some("me@buero")).unwrap();
    assert_eq!(code, 0);
    let section = "\n[machine.\"Büro 2\"]\nprofiles = [\"office\"]\nssh = \"me@buero\"\n";
    let after = text(&sys);
    assert!(after.contains(section), "{after}");
    assert_eq!(after.replace(section, ""), HOUSE);
}

#[test]
fn an_address_the_profile_gives_anyway_is_not_written_down() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    add(&ctx, "Pro", &["office"], Some("me@Pro.local")).unwrap();
    let after = text(&sys);
    assert!(after.contains("[machine.Pro]\n"), "{after}");
    assert!(!after.contains("me@Pro.local"), "{after}");
}

#[test]
fn names_that_mean_something_else_are_refused() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    let long = "x".repeat(101);
    let bad = [
        "",
        " ",
        "Pro ",
        "-pro",
        "here",
        "Shared",
        "BASE",
        "machine:Pro",
        "Profile:x",
        "a,b",
        "@office",
        "M*",
        "Pro?",
        "a\nb",
        "a\u{202e}b",
        ".git",
        ".GIT",
        &long,
    ];
    for name in bad {
        let said = message(add(&ctx, name, &[], None));
        assert!(
            said.contains("does not work as the name"),
            "{name:?}: {said}"
        );
        let said = message(rename(&ctx, "Desk", name));
        assert!(
            said.contains("does not work as the name"),
            "{name:?}: {said}"
        );
    }
    for name in ["mini", "MINI", "desk"] {
        let said = message(add(&ctx, name, &[], None));
        assert!(said.contains("would share the folder"), "{name:?}: {said}");
    }
    let said = message(rename(&ctx, "Desk", "mini"));
    assert!(said.contains("would share the folder"), "{said}");
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn a_name_that_is_taken_or_unknown_changes_nothing() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    let said = message(add(&ctx, "Desk", &[], None));
    assert!(said.contains("[machine.Desk] is already in"), "{said}");
    let said = message(rename(&ctx, "Desk", "Mini"));
    assert!(said.contains("[machine.Mini] is already in"), "{said}");
    let said = message(rename(&ctx, "Nobody", "Studio"));
    assert!(said.contains("there is no machine Nobody"), "{said}");
    assert!(said.contains("Anna's Air, Desk, Mini"), "{said}");
    let said = message(remove(&ctx, "Nobody"));
    assert!(said.contains("there is no machine Nobody"), "{said}");
    let said = message(remove(&ctx, "desk"));
    assert!(said.contains("there is no machine desk"), "{said}");
    let said = message(add(&ctx, "Pro", &["nothing"], None));
    assert!(said.contains("there is no profile nothing"), "{said}");
    let said = message(add(&ctx, "Pro", &[], Some("-oProxyCommand=x")));
    assert!(!said.contains("no error"), "{said}");
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn the_first_section_goes_to_this_mac() {
    let sys = setup_as("Mini", "[defaults.\"dev.t\"]\nk = 1\n");
    let repo = Some(PathBuf::from("/repo"));
    let ctx = Ctx::load(&sys, repo, None, Some(PathBuf::from("/state.json"))).unwrap();
    let said = message(add(&ctx, "Desk", &[], None));
    assert!(said.contains("this Mac would lose it"), "{said}");
    assert_eq!(text(&sys), "[defaults.\"dev.t\"]\nk = 1\n");
    add(&ctx, "Mini", &[], None).unwrap();
    assert!(text(&sys).contains("[machine.Mini]"));
}

#[test]
fn a_rename_keeps_comments_and_order_and_takes_the_files_along() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "The Desk").unwrap(), 0);
    let wanted = HOUSE.replace("[machine.Desk", "[machine.\"The Desk\"");
    assert_eq!(text(&sys), wanted);
    let there = |rel: &str| sys.file_text(&Path::new("/repo/files/machines").join(rel));
    assert_eq!(there("The Desk/.vimrc").as_deref(), Some("desk\n"));
    assert_eq!(there("The Desk/.config/a").as_deref(), Some("a\n"));
    assert_eq!(there("Desk/.vimrc"), None);
    assert_eq!(there("Mini/.vimrc").as_deref(), Some("mini\n"));
}

#[test]
fn a_section_written_on_one_line_is_renamed_in_place() {
    for config in [
        "machine = { Desk = { ssh = \"me@desk\" }, Mini = {} } # all\n",
        "machine = {   Desk   = { ssh = \"me@desk\" }, Mini = {} }\n",
        "machine.Desk.ssh = \"me@desk\" # d\nmachine.Mini.ssh = \"me@mini\"\n",
        "[machine]\n# hers\nDesk = { ssh = \"me@desk\" }\nMini = {}\n",
    ] {
        let sys = setup_as("Mini", config);
        let (ctx, _) = load(&sys);
        assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
        let wanted = config.replacen("Desk", "Studio", 1);
        assert_eq!(text(&sys), wanted);
    }
}

#[test]
fn the_old_name_need_not_load_any_more() {
    let config = "[apps.t.values]\nk = 1\n\n[machine.Desk.apps.t]\ndomain = \"dev.t\"\n\n[machine.Mini.apps.t]\ndomain = \"dev.t\"\n";
    let sys = setup_as("Desk", config);
    let ctx = as_itself(&sys);
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    assert_eq!(text(&sys), config.replace("Desk", "Studio"));
}

#[test]
fn renaming_another_mac_leaves_what_this_one_remembers() {
    let sys = house("Mini");
    remembered(&sys, "Mini");
    let (ctx, _) = load(&sys);
    rename(&ctx, "Desk", "Studio").unwrap();
    assert_eq!(owner(&sys).as_deref(), Some("Mini"));
}

fn desk_with_a_secret() -> FakeSystem {
    let sys = house("Desk");
    remembered(&sys, "Desk");
    let ctx = as_itself(&sys);
    let seen = heimr::secrets::seen::path(&ctx);
    let fact = r#"{"copy":"c","seal":"s","values":[]}"#;
    let old = r#"{"copy":"older","seal":"s","values":[]}"#;
    let facts = format!(
        r#"{{"key":"{}","files":{{".netrc":{{"Desk":{fact},"Studio":{old},"Mini":{old}}}}}}}"#,
        "00".repeat(32)
    );
    sys.add_file(&seen, facts.as_bytes());
    sys.add_file(&commands::before_path(&ctx), saved_for("Desk").as_bytes());
    drop(ctx);
    sys
}

fn saved_for(machine: &str) -> String {
    format!(
        r#"{{"layers":["machine:{machine}","shared"],"repo":{{"machine:{machine}":{{"sleep":5}}}},"sleep":1}}"#
    )
}

fn saved_values(sys: &FakeSystem) -> serde_json::Value {
    let kept = sys.file_text(Path::new("/headless-before.json")).unwrap();
    serde_json::from_str(&kept).unwrap()
}

fn followed(sys: &FakeSystem) {
    assert_eq!(owner(sys).as_deref(), Some("Studio"));
    let ctx = as_itself(sys);
    let seen = sys.file_text(&heimr::secrets::seen::path(&ctx)).unwrap();
    let seen: serde_json::Value = serde_json::from_str(&seen).unwrap();
    let facts = &seen["files"][".netrc"];
    assert_eq!(facts["Studio"]["copy"], "c", "{seen}");
    assert_eq!(facts["Mini"]["copy"], "older", "{seen}");
    assert!(facts["Desk"].is_null(), "{seen}");
    let saved = saved_values(sys);
    assert_eq!(
        saved["layers"],
        serde_json::json!(["shared", "machine:Studio"])
    );
    assert_eq!(
        saved["repo"],
        serde_json::json!({"machine:Studio": {"sleep": 5}})
    );
    assert_eq!(saved["sleep"], 1);
    assert_eq!(text(sys), HOUSE.replace("[machine.Desk", "[machine.Studio"),);
    let folder = Path::new("/repo/files/machines/Studio/.vimrc");
    assert_eq!(sys.file_text(folder).as_deref(), Some("desk\n"));
    assert!(!sys.is_dir(Path::new("/repo/files/machines/Desk")));
}

#[test]
fn what_this_mac_remembers_follows_the_new_name() {
    let sys = desk_with_a_secret();
    let ctx = as_itself(&sys);
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    followed(&sys);
    let studio = Some("Studio".to_string());
    let state = Some(PathBuf::from("/state.json"));
    let ctx = Ctx::load(&sys, Some(PathBuf::from("/repo")), studio, state).unwrap();
    sys.set_plist(
        "defaults export dev.t -",
        &crate::support::dict(&[
            ("k", crate::support::int(2)),
            ("only", crate::support::s("desk")),
        ]),
    );
    let state = State::load(&sys, &ctx.state_path).unwrap();
    let rows = commands::collect(&ctx, &state, Some("defaults"), None).unwrap();
    let status = crate::support::row_status(&rows, "defaults/dev.t/k");
    assert_eq!(status, heimr::model::Status::InSync);
}

#[test]
fn a_second_run_finishes_a_rename_that_stopped_at_any_step() {
    let steps = [
        "rename /repo/heimr.toml.tmp /repo/heimr.toml",
        "rename /repo/files/machines/Desk /repo/files/machines/Studio",
        "rename /state.json.tmp /state.json",
        "write /state.secrets",
        "write /headless-before.json",
    ];
    for step in steps {
        let sys = desk_with_a_secret();
        sys.fail_once(step);
        let first = rename(&as_itself(&sys), "Desk", "Studio");
        let clean = first.is_ok_and(|code| code == 0);
        assert!(!clean, "{step} was never reached: {:?}", sys.calls());
        let second = rename(&as_itself(&sys), "Desk", "Studio");
        assert_eq!(second.unwrap(), 0, "after {step}");
        followed(&sys);
        let calls = sys.calls().len();
        assert_eq!(rename(&as_itself(&sys), "Desk", "Studio").unwrap(), 0);
        let wrote = sys.calls()[calls..]
            .iter()
            .any(|c| c.starts_with("write ") || c.starts_with("rename "));
        assert!(!wrote, "a third run writes: {:?}", &sys.calls()[calls..]);
    }
}

#[test]
fn a_target_folder_with_files_stops_the_rename_before_it_starts() {
    let sys = desk_with_a_secret();
    sys.add_file(Path::new("/repo/files/machines/Studio/.zshrc"), b"z\n");
    let said = message(rename(&as_itself(&sys), "Desk", "Studio"));
    assert!(said.contains("both hold files"), "{said}");
    assert_eq!(text(&sys), HOUSE);
    assert_eq!(owner(&sys).as_deref(), Some("Desk"));
}

#[test]
fn a_linked_folder_is_not_moved() {
    let sys = setup_as("Mini", HOUSE);
    sys.add_file(Path::new("/elsewhere/.vimrc"), b"x\n");
    sys.add_dir_link(
        Path::new("/repo/files/machines/Desk"),
        Path::new("/elsewhere"),
    );
    let (ctx, _) = load(&sys);
    for said in [
        message(rename(&ctx, "Desk", "Studio")),
        message(remove(&ctx, "Desk")),
    ] {
        assert!(said.contains("is a symbolic link"), "{said}");
    }
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn damaged_local_files_stop_the_rename_before_it_starts() {
    let sys = desk_with_a_secret();
    let ctx = as_itself(&sys);
    sys.add_file(&remote::fleet_path(&ctx), b"{");
    let said = message(rename(&ctx, "Desk", "Studio"));
    assert!(!said.contains("no error"), "{said}");
    assert_eq!(text(&sys), HOUSE);
    let sys = desk_with_a_secret();
    let ctx = as_itself(&sys);
    sys.add_file(Path::new("/state.json"), b"{");
    let said = message(rename(&ctx, "Desk", "Studio"));
    assert!(!said.contains("no error"), "{said}");
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn damaged_values_from_headless_on_do_not_stop_a_rename() {
    let sys = desk_with_a_secret();
    sys.add_file(Path::new("/headless-before.json"), b"{");
    assert_eq!(rename(&as_itself(&sys), "Desk", "Studio").unwrap(), 0);
    assert_eq!(owner(&sys).as_deref(), Some("Studio"));
    let kept = sys.file_text(Path::new("/headless-before.json"));
    assert_eq!(kept.as_deref(), Some("{"));
}

#[test]
fn renaming_another_mac_leaves_the_values_from_headless_on_alone() {
    let sys = house("Mini");
    remembered(&sys, "Mini");
    let saved = saved_for("Mini");
    sys.add_file(Path::new("/headless-before.json"), saved.as_bytes());
    assert_eq!(rename(&as_itself(&sys), "Desk", "Studio").unwrap(), 0);
    let kept = sys.file_text(Path::new("/headless-before.json"));
    assert_eq!(kept.as_deref(), Some(saved.as_str()));
}

const PRINT: &str = "SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98";
const OTHER: &str = "SHA256:C1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98";

fn fleet(sys: &FakeSystem, ctx: &Ctx) -> serde_json::Value {
    let kept = sys.file_text(&remote::fleet_path(ctx)).unwrap();
    serde_json::from_str(&kept).unwrap()
}

#[test]
fn the_trust_in_a_mac_and_its_host_key_move_along() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Desk", PRINT).unwrap();
    let hosts = ctx.home.join(power::UNLOCK_HOSTS);
    let (old, new) = (power::unlock_alias("Desk"), power::unlock_alias("Studio"));
    let long = format!("{old}-2 ssh-ed25519 B\n");
    sys.add_file(&hosts, format!("{old} ssh-ed25519 A\n{long}").as_bytes());
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    let kept = fleet(&sys, &ctx);
    assert_eq!(kept["trusted"]["Studio"], PRINT, "{kept}");
    assert!(kept["trusted"]["Desk"].is_null(), "{kept}");
    let hosts = sys.file_text(&hosts).unwrap();
    assert_eq!(hosts, format!("{new} ssh-ed25519 A\n{long}"));
}

#[test]
fn two_different_keys_are_never_mixed() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Desk", PRINT).unwrap();
    add(&ctx, "Studio", &[], None).unwrap();
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Studio", OTHER).unwrap();
    sys.add_file(Path::new("/repo/heimr.toml"), HOUSE.as_bytes());
    let (ctx, _) = load(&sys);
    let said = message(rename(&ctx, "Desk", "Studio"));
    assert!(said.contains("`heimr fleet remove Studio`"), "{said}");
    assert_eq!(text(&sys), HOUSE);
    assert_eq!(fleet(&sys, &ctx)["trusted"]["Studio"], OTHER);
    let renamed = HOUSE.replace("[machine.Desk", "[machine.Studio");
    sys.add_file(Path::new("/repo/heimr.toml"), renamed.as_bytes());
    let (ctx, _) = load(&sys);
    let folder = Path::new("/repo/files/machines/Desk");
    sys.rename(folder, Path::new("/repo/files/machines/Studio"))
        .unwrap();
    let said = message(rename(&ctx, "Desk", "Studio"));
    let command = format!("`heimr fleet trust Studio {PRINT}`");
    assert!(said.contains(&command), "{said}");
    assert_eq!(fleet(&sys, &ctx)["trusted"]["Studio"], OTHER);
    remote::trust(&ctx, "Studio", PRINT).unwrap();
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    let trusted = &fleet(&sys, &ctx)["trusted"];
    assert_eq!(trusted, &serde_json::json!({"Studio": PRINT}));
}

#[test]
fn nothing_happens_without_a_yes() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    let asks = Rename {
        old: "Desk",
        new: "Studio",
        yes: false,
        follow: false,
    };
    let removes = Remove {
        name: "Desk",
        yes: false,
        trust_is_gone: false,
    };
    assert_eq!(machines::rename(&ctx, &asks).unwrap(), 2);
    assert_eq!(machines::remove(&ctx, &removes).unwrap(), 2);
    for answer in ["n", ""] {
        sys.set_answers(&[answer]);
        assert_eq!(machines::rename(&ctx, &asks).unwrap(), 2);
        sys.set_answers(&[answer]);
        assert_eq!(machines::remove(&ctx, &removes).unwrap(), 2);
    }
    assert_eq!(text(&sys), HOUSE);
    assert!(!sys.called("/usr/bin/trash"));
    sys.set_answers(&["y"]);
    assert_eq!(machines::rename(&ctx, &asks).unwrap(), 0);
    assert_ne!(text(&sys), HOUSE);
}

#[test]
fn a_removal_takes_the_section_and_puts_the_files_into_the_trash() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
    let after = text(&sys);
    let (from, upto) = ("# the big one", "[machine.\"Anna");
    let gone = HOUSE.find(from).unwrap()..HOUSE.find(upto).unwrap();
    assert_eq!(after, HOUSE.replace(&HOUSE[gone], ""));
    assert!(sys.called("/usr/bin/trash -s /repo/files/machines/Desk"));
    let left = Path::new("/repo/files/machines/Mini/.vimrc");
    assert!(sys.file(left).is_some());
}

#[test]
fn a_name_without_a_section_never_reaches_the_files_of_another() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    for name in ["", " ", "desk", "DESK", "-x"] {
        let said = message(remove(&ctx, name));
        assert!(said.contains("there is no machine"), "{name:?}: {said}");
        let said = message(rename(&ctx, name, "Anna's Air"));
        assert!(said.contains("there is no machine"), "{name:?}: {said}");
    }
    for name in [".", "..", "/", "../machines", "files"] {
        assert!(remove(&ctx, name).is_err(), "{name:?}");
        let _ = rename(&ctx, name, "Anna's Air");
    }
    for rel in ["Desk/.vimrc", "Desk/.config/a", "Mini/.vimrc"] {
        let path = Path::new("/repo/files/machines").join(rel);
        assert!(sys.file(&path).is_some(), "{rel}");
    }
    let odd = Path::new("/repo/files/machines/-x/.vimrc");
    sys.add_file(odd, b"x\n");
    let said = message(rename(&ctx, "-x", "Anna's Air"));
    assert!(said.contains("there is no machine"), "{said}");
    assert!(sys.file(odd).is_some());
    assert!(!sys.called("/usr/bin/trash"));
    assert_eq!(text(&sys), HOUSE);
}

#[test]
fn a_section_whose_name_reads_as_an_option_is_refused() {
    for (config, said) in [
        (
            "[machine.Mini]\n\n[machine.\"--web=https://git.example\"]\n",
            "[machine.\"--web=https://git.example\"]",
        ),
        ("[profile.\"-x\"]\n", "[profile.-x]"),
        ("[machine]\n\"--yes\" = {}\n", "[machine.--yes]"),
    ] {
        let why = message(heimr::config::Config::parse(config).map(|_| 0));
        let wanted = format!(
            "heimr.toml has {said}, and every command reads a name that starts with - as an option; give the section another name"
        );
        assert_eq!(why, wanted);
    }
    let fine = "[machine.\"Mini -x\"]\nprofiles = [\"a-b\"]\n\n[profile.a-b]\n";
    assert!(heimr::config::Config::parse(fine).is_ok());
}

#[test]
fn a_heading_above_a_removed_section_stays() {
    let config =
        "[machine.Mini]\n\n# ---- laptops ----\n\n# hers\n[machine.Air]\n\n[machine.Pro]\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Air").unwrap(), 0);
    let wanted = "[machine.Mini]\n\n# ---- laptops ----\n\n[machine.Pro]\n";
    assert_eq!(text(&sys), wanted);
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Pro").unwrap(), 0);
    assert!(text(&sys).contains("# ---- laptops ----"));
}

#[test]
fn a_folder_the_trash_did_not_take_goes_with_the_next_run() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    sys.fail_once("/usr/bin/trash -s /repo/files/machines/Desk");
    assert_eq!(remove(&ctx, "Desk").unwrap(), 1);
    assert!(!text(&sys).contains("Desk"));
    let file = Path::new("/repo/files/machines/Desk/.vimrc");
    assert!(sys.file(file).is_some());
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
    assert!(sys.file(file).is_none());
    let (ctx, _) = load(&sys);
    assert!(message(remove(&ctx, "Desk")).contains("there is no machine Desk"));
}

#[test]
fn a_mac_that_is_trusted_or_the_last_one_stays() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    remote::trust(&ctx, "Desk", PRINT).unwrap();
    assert_eq!(remove(&ctx, "Desk").unwrap(), 1);
    assert_eq!(text(&sys), HOUSE);
    let gone = Remove {
        name: "Desk",
        yes: true,
        trust_is_gone: true,
    };
    assert_eq!(machines::remove(&ctx, &gone).unwrap(), 0);
    let config = "[machine.Mini]\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Mini").unwrap(), 1);
    assert_eq!(text(&sys), config);
}

fn with_agent(sys: &FakeSystem, ctx: &Ctx, machine: &str) {
    let plist = format!(
        "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>Label</key><string>dev.heimr.agent</string><key>ProgramArguments</key><array><string>/bin/heimr</string><string>--repo</string><string>/repo</string><string>--machine</string><string>{machine}</string><string>--state</string><string>/state.json</string><string>agent</string><string>run</string></array></dict></plist>"
    );
    sys.add_file(&agent::plist_path(ctx), plist.as_bytes());
}

#[test]
fn the_section_of_a_running_agent_stays() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    with_agent(&sys, &ctx, "Mini");
    assert_eq!(remove(&ctx, "Mini").unwrap(), 1);
    assert_eq!(text(&sys), HOUSE);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
}

#[test]
fn the_section_of_a_mac_that_takes_requests_stays() {
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    let grant =
        "{\"mode\":\"read\",\"keys\":[\"ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIIvx6JZy+WkvJEr4O1oKD3fVPnsq7HuGVF7hs5SSTLaN x\"],\"areas\":[],\"until\":null,\"poll\":0,\"granted\":0}";
    sys.add_file(&remote::grant_path(&ctx), grant.as_bytes());
    assert_eq!(remove(&ctx, "Mini").unwrap(), 1);
    assert_eq!(text(&sys), HOUSE);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
}

#[test]
fn an_agent_with_a_name_of_its_own_gets_the_new_one() {
    let sys = house("Anything");
    remembered(&sys, "Desk");
    let ctx = as_itself(&sys);
    with_agent(&sys, &ctx, "Desk");
    sys.set_output("id -u", 0, "501\n");
    sys.set_output_prefix("launchctl", 0, "");
    assert_eq!(rename(&ctx, "Desk", "Studio & Co").unwrap(), 0);
    let plist = sys.file(&agent::plist_path(&ctx)).unwrap();
    let plist = plist::Value::from_reader_xml(plist.as_slice()).unwrap();
    let words = plist.as_dictionary().unwrap()["ProgramArguments"]
        .as_array()
        .unwrap();
    let words: Vec<&str> = words.iter().filter_map(plist::Value::as_string).collect();
    let wanted = "/bin/heimr|--repo|/repo|--machine|Studio & Co|--state|/state.json|agent|run";
    assert_eq!(words.join("|"), wanted);
    assert!(sys.called("launchctl bootstrap gui/501"));
}

#[test]
fn removal_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    remove(&ctx, "Desk").unwrap();
}

#[test]
fn a_removal_names_what_no_other_section_holds() {
    let out = printed!("removal_scenario");
    assert!(out.contains("defaults dev.t only: desk"), "{out}");
    assert!(out.contains("defaults dev.t k: 2"), "{out}");
    assert!(
        out.contains("only there") && out.contains(".vimrc"),
        "{out}"
    );
    assert!(out.contains("no Git repository"), "{out}");
    assert!(!out.contains("profiles: office"), "{out}");
}

#[test]
fn held_elsewhere_scenario() {
    if !crate::support::child() {
        return;
    }
    let config = "[machine.Desk]\npackages.formulae = [\"tree\", \"jq\"]\n\n[machine.Mini]\npackages.formulae = [\"jq\"]\n";
    let sys = setup_as("Mini", config);
    let same = b"same\n";
    sys.add_file(Path::new("/repo/files/machines/Desk/.same"), same);
    sys.add_file(Path::new("/repo/files/machines/Mini/.same"), same);
    sys.add_file(Path::new("/repo/files/machines/Desk/.alone"), b"alone\n");
    let (ctx, _) = load(&sys);
    remove(&ctx, "Desk").unwrap();
}

#[test]
fn a_removal_leaves_out_what_another_section_holds_too() {
    let out = printed!("held_elsewhere_scenario");
    assert!(out.contains("packages formulae: tree"), "{out}");
    assert!(!out.contains("jq"), "{out}");
    assert!(out.contains(".alone"), "{out}");
    assert!(!out.contains(".same"), "{out}");
}

#[test]
fn other_mac_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    rename(&ctx, "Desk", "Big Studio").unwrap();
}

#[test]
fn renaming_another_mac_prints_what_to_run_over_there() {
    let out = printed!("other_mac_scenario");
    assert!(
        out.contains("On Desk, once the new name is published"),
        "{out}"
    );
    assert!(
        out.contains("\n  heimr machine rename Desk 'Big Studio'"),
        "{out}"
    );
    assert!(out.contains("me@Big Studio.local"), "{out}");
    assert!(!out.contains("scutil"), "{out}");
}

#[test]
fn acting_as_another_mac_scenario() {
    if !crate::support::child() {
        return;
    }
    for remembers in [true, false] {
        let sys = house("Mini");
        if remembers {
            remembered(&sys, "Mini");
        }
        let desk = Some("Desk".to_string());
        let state = Some(PathBuf::from("/state.json"));
        let ctx = Ctx::load(&sys, Some(PathBuf::from("/repo")), desk, state).unwrap();
        rename(&ctx, "Desk", "Studio").unwrap();
    }
}

#[test]
fn acting_as_another_mac_does_not_make_this_one_it() {
    let out = printed!("acting_as_another_mac_scenario");
    let there = out.matches("On Desk, once the new name is published");
    assert_eq!(there.count(), 2, "{out}");
    assert!(!out.contains("scutil"), "{out}");
}

#[test]
fn own_name_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Desk");
    sys.set_variable("HEIMR_MACHINE", "Desk");
    rename(&as_itself(&sys), "Desk", "Studio").unwrap();
}

#[test]
fn a_name_that_no_longer_fits_the_computer_shows_both_ways_out() {
    let out = printed!("own_name_scenario");
    let still = "this Mac still has the name \"Desk\"; heimr uses Studio";
    assert!(out.contains(still), "{out}");
    assert!(
        out.contains("sudo scutil --set ComputerName Studio"),
        "{out}"
    );
    assert!(out.contains("export HEIMR_MACHINE=Studio"), "{out}");
    assert!(out.contains("HEIMR_MACHINE is \"Desk\""), "{out}");
    assert!(!out.contains("On Desk"), "{out}");
}

#[test]
fn list_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Mini");
    let (ctx, _) = load_as(&sys, "Mini");
    machines::list(&ctx, true).unwrap();
}

#[test]
fn the_list_tells_names_profiles_and_sections() {
    let out = printed!("list_scenario");
    let from = out.find("[\n").unwrap();
    let upto = out.rfind("\n]").unwrap() + 2;
    let list: serde_json::Value = serde_json::from_str(&out[from..upto]).unwrap();
    let wanted = serde_json::json!([
        {"name": "Anna's Air", "this_mac": false, "control": false, "profiles": [],
         "ssh": "anna@air", "sets": [], "files": 0},
        {"name": "Desk", "this_mac": false, "control": false, "profiles": ["office"],
         "ssh": "me@Desk.local", "sets": ["defaults"], "files": 2},
        {"name": "Mini", "this_mac": true, "control": false, "profiles": [],
         "ssh": null, "sets": [], "files": 1}
    ]);
    assert_eq!(list, wanted);
}

const NAMED: &str = "[machine.Desk.system]\ncomputer_name = \"Desk\" # on the door\nfirewall = true\n\n[machine.Mini.system]\ncomputer_name = \"Mini\"\n";

#[test]
fn a_rename_takes_the_computer_name_along() {
    let sys = setup_as("Mini", NAMED);
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "The Desk").unwrap(), 0);
    let wanted = NAMED
        .replace("[machine.Desk", "[machine.\"The Desk\"")
        .replace("\"Desk\" # on", "\"The Desk\" # on");
    assert_eq!(text(&sys), wanted);
    let (ctx, _) = load(&sys);
    assert!(commands::problems(&ctx).unwrap().is_empty());
}

#[test]
fn a_rename_in_a_section_on_one_line_takes_the_computer_name_along() {
    let config = "machine = { Desk = { system = { computer_name = \"Desk\" } }, Mini = {} }\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    assert_eq!(text(&sys), config.replace("Desk", "Studio"));
}

#[test]
fn named_by_heimr_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("Desk", NAMED);
    rename(&as_itself(&sys), "Desk", "Studio").unwrap();
}

#[test]
fn heimr_gives_the_mac_the_new_name_when_the_key_is_there() {
    let out = printed!("named_by_heimr_scenario");
    assert!(
        out.contains("computer_name is \"Studio\" there too"),
        "{out}"
    );
    assert!(
        out.contains("heimr --machine Studio apply system computer_name"),
        "{out}"
    );
    assert!(!out.contains("sudo scutil"), "{out}");
}

const BINARY: &str = "[machine.Desk.defaults.\"dev.t\"]\nblob = { base64 = \"AAEC\" }\na = 1\nb = 2\n\n[machine.Mini.defaults.\"dev.t\"]\na = 1\nother = { base64 = \"AAED\" }\n";

#[test]
fn binary_values_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("Mini", BINARY);
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
    assert!(!text(&sys).contains("Desk"));
}

#[test]
fn a_section_with_binary_values_is_listed_value_by_value() {
    let out = printed!("binary_values_scenario");
    assert!(out.contains("no longer in heimr.toml"), "{out}");
    assert!(
        out.contains("defaults dev.t blob: <3 bytes 000102>"),
        "{out}"
    );
    assert!(out.contains("defaults dev.t b: 2"), "{out}");
    assert!(!out.contains("defaults dev.t a: 1"), "{out}");
}

fn sharing(old: &str, other: &str, folder: &str) -> FakeSystem {
    let config = format!("[machine.{old:?}]\n\n[machine.{other:?}]\n\n[machine.Mini]\n");
    let sys = setup_as("Mini", &config);
    let file = format!("/repo/files/machines/{folder}/.zshrc");
    sys.add_file(Path::new(&file), b"z\n");
    sys
}

#[test]
fn a_folder_that_two_sections_share_stays_with_the_other_one() {
    for (old, other, folder) in [
        ("studio", "Studio", "studio"),
        ("a/b", "a-b", "a-b"),
        ("a-b", "a/b", "a-b"),
    ] {
        let file = PathBuf::from(format!("/repo/files/machines/{folder}/.zshrc"));
        let sys = sharing(old, other, folder);
        let (ctx, _) = load(&sys);
        assert_eq!(rename(&ctx, old, "Spare").unwrap(), 0);
        assert!(sys.file(&file).is_some(), "rename {old}");
        assert!(text(&sys).contains("[machine.Spare]"), "{old}");
        let sys = sharing(old, other, folder);
        let (ctx, _) = load(&sys);
        assert_eq!(remove(&ctx, old).unwrap(), 0);
        assert!(sys.file(&file).is_some(), "remove {old}");
        assert!(!sys.called("/usr/bin/trash"), "remove {old}");
        let (ctx, _) = load(&sys);
        assert!(message(remove(&ctx, old)).contains("there is no machine"));
    }
}

#[test]
fn what_this_mac_remembers_follows_out_of_a_shared_folder() {
    let sys = sharing("Spare", "Studio", "Studio");
    let file = Path::new("/repo/files/machines/Studio/.zshrc");
    remembered(&sys, "studio");
    let ctx = as_itself(&sys);
    assert_eq!(rename(&ctx, "studio", "Spare").unwrap(), 0);
    assert_eq!(owner(&sys).as_deref(), Some("Spare"));
    assert!(sys.file(file).is_some());
}

const POINTED: &str = "[machine.Desk]\n\n[machine.Mini.files]\ndir = \"./files/machines/desk\"\n";

#[test]
fn a_folder_that_files_dir_of_another_section_names_stays() {
    for config in [POINTED, &POINTED.replace("desk", "Desk/home")] {
        let world = || {
            let sys = setup_as("Mini", config);
            sys.add_file(Path::new("/repo/files/machines/Desk/home/.a"), b"d\n");
            sys
        };
        let file = Path::new("/repo/files/machines/Desk/home/.a");
        let sys = world();
        let (ctx, _) = load(&sys);
        assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
        assert!(sys.file(file).is_some(), "{config}");
        let sys = world();
        let (ctx, _) = load(&sys);
        assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
        assert!(sys.file(file).is_some(), "{config}");
    }
}

#[test]
fn shared_folder_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = sharing("studio", "Studio", "studio");
    let (ctx, _) = load(&sys);
    remove(&ctx, "studio").unwrap();
    let sys = sharing("studio", "Studio", "studio");
    let (ctx, _) = load(&sys);
    rename(&ctx, "studio", "Spare").unwrap();
    let sys = setup_as("Mini", POINTED);
    sys.add_file(Path::new("/repo/files/machines/Desk/.vimrc"), b"d\n");
    let (ctx, _) = load(&sys);
    remove(&ctx, "Desk").unwrap();
    let own = POINTED.replace("Mini.files", "Desk.files") + "\n[machine.Mini]\n";
    let sys = setup_as("Mini", &own);
    sys.add_file(Path::new("/repo/files/machines/Desk/.vimrc"), b"d\n");
    let (ctx, _) = load(&sys);
    rename(&ctx, "Desk", "Studio Two").unwrap();
}

#[test]
fn a_shared_folder_is_named_with_its_other_owner() {
    let out = printed!("shared_folder_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let stays = "files/machines/studio remains, because it is also the folder of [machine.Studio]";
    assert_eq!(out.matches(stays).count(), 2, "{out}");
    assert!(out.contains("copy what Spare needs"), "{out}");
    assert!(!out.contains("copy what Studio Two needs"), "{out}");
    let own = "also the files.dir of [machine.\"Studio Two\"]";
    assert!(out.contains(own), "{out}");
    let stays = "files/machines/Desk remains, because it is also the files.dir of [machine.Mini]";
    assert!(out.contains(stays), "{out}");
    assert!(!out.contains("to the Trash"), "{out}");
}

#[test]
fn a_comment_at_the_end_of_the_file_stays_there() {
    let config = "[machine.Mini]\n\n[machine.Desk.defaults.\"dev.t\"]\na = 1\n# b = 2\n";
    let sys = setup_as("Mini", config);
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    assert_eq!(text(&sys), config.replace("Desk", "Studio"));
}

#[test]
fn a_section_not_found_scenario() {
    if !crate::support::child() {
        return;
    }
    let after = HOUSE.replace("[machine.Desk", "[machine.Studio");
    for variable in [None, Some("Desk"), Some("Studio")] {
        println!("== {variable:?}");
        let sys = setup_as("Desk", &after);
        if let Some(name) = variable {
            sys.set_variable("HEIMR_MACHINE", name);
        }
        assert_eq!(rename(&as_itself(&sys), "Desk", "Studio").unwrap(), 0);
    }
    println!("== other");
    let sys = setup_as("Mini", &after);
    assert_eq!(rename(&as_itself(&sys), "Desk", "Studio").unwrap(), 0);
}

#[test]
fn a_mac_that_does_not_find_its_section_is_told_how_every_time() {
    let out = crate::support::rerun_in(module_path!(), "a_section_not_found_scenario");
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    let parts: Vec<&str> = out.split("== ").skip(1).collect();
    assert_eq!(parts.len(), 4, "{out}");
    let told = |part: &str| {
        let ways = [
            "sudo scutil --set ComputerName Studio",
            "export HEIMR_MACHINE=Studio",
        ];
        ways.iter().filter(|way| part.contains(**way)).count()
    };
    let found: Vec<usize> = parts.iter().map(|part| told(part)).collect();
    assert_eq!(found, [2, 2, 0, 0], "{out}");
}

#[test]
fn unreachable_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Mini");
    let (ctx, _) = load(&sys);
    println!("== rename");
    rename(&ctx, "Desk", "Big Studio").unwrap();
    println!("== add");
    let (ctx, _) = load(&sys);
    add(&ctx, "Büro 2", &["office"], None).unwrap();
    println!("== add with an address");
    let (ctx, _) = load(&sys);
    add(&ctx, "Büro 3", &["office"], Some("me@buero")).unwrap();
    println!("== assign");
    let (ctx, _) = load(&sys);
    add(&ctx, "Pro 4", &[], None).unwrap();
    let (ctx, _) = load(&sys);
    let machines = ["Pro 4".to_string()];
    let assign = heimr::profiles::Assign {
        profile: "office",
        machines: &machines,
    };
    heimr::profiles::assign(&ctx, &assign).unwrap();
}

#[test]
fn an_address_that_ssh_does_not_take_is_named_at_once() {
    let out = printed!("unreachable_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let bad = "does not work as an SSH address";
    for (address, ssh, header) in [
        (
            "me@Big Studio.local",
            "me@Desk.local",
            "[machine.\"Big Studio\"]",
        ),
        ("me@Büro 2.local", "user@host", "[machine.\"Büro 2\"]"),
        ("me@Pro 4.local", "user@host", "[machine.\"Pro 4\"]"),
    ] {
        let said = format!(
            "{address:?}, which a profile makes from the name, {bad}; ssh = {ssh:?} under {header}"
        );
        assert!(out.contains(&said), "{said}: {out}");
    }
    assert_eq!(out.matches(bad).count(), 3, "{out}");
    assert!(!out.contains("will reach it at"), "{out}");
    assert!(!out.contains("is reached at me@Pro"), "{out}");
}

#[test]
fn default_repository_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = setup_as("Boss", "[machine.Boss]\n");
    let home = sys.home();
    let usual = home.join(".config/heimr/repo/heimr.toml");
    sys.add_file(&usual, b"[machine.Boss]\n");
    sys.add_file(Path::new("/third/heimr.toml"), b"[machine.Boss]\n");
    let listed = br#"{"projects":{"Film":"/repo","Third":"/third"}}"#;
    sys.add_file(&heimr::projects::list_path(&home), listed);
    rename(&as_itself(&sys), "Boss", "Chef").unwrap();
    println!("== from there");
    let repo = Some(home.join(".config/heimr/repo"));
    let state = Some(PathBuf::from("/state.json"));
    let ctx = Ctx::load_with(&sys, repo, None, state, true).unwrap();
    rename(&ctx, "Boss", "Chef").unwrap();
}

#[test]
fn a_rename_names_the_default_repository_although_it_is_not_listed() {
    let out = printed!("default_repository_scenario");
    let (first, second) = out.split_once("== from there").unwrap();
    assert!(
        first.contains("heimr --project Third machine rename Boss Chef"),
        "{out}"
    );
    let usual = "/.config/heimr/repo machine rename Boss Chef";
    assert!(first.contains(usual) && first.contains("--repo "), "{out}");
    assert!(
        first.contains("~/.config/heimr/repo knows this Mac"),
        "{out}"
    );
    assert!(!second.contains(usual), "{out}");
}

#[test]
fn left_folder_scenario() {
    if !crate::support::child() {
        return;
    }
    let config = "files.dir = \"files/home\"\n\n[machine.Desk]\nprofiles = [\"office\"]\nfiles.dir = \"files/desk/home\"\n\n[machine.Mini]\nfiles.dir = \"files/mini\"\n\n[machine.Pro]\nfiles.dir = \"files/mini\"\n\n[profile.office]\n";
    for name in ["Desk", "Mini"] {
        println!("== {name}");
        let sys = setup_as("Pro", config);
        for rel in [
            "home/.a",
            "desk/home/.b",
            "desk/profiles/office/.c",
            "desk/machines/Desk/.d",
            "mini/.e",
        ] {
            sys.add_file(&Path::new("/repo/files").join(rel), b"x\n");
        }
        let (ctx, _) = load(&sys);
        remove(&ctx, name).unwrap();
    }
}

#[test]
fn a_removal_names_the_folders_nobody_reads_any_more() {
    let out = printed!("left_folder_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (desk, mini) = out.split_once("== Mini").unwrap();
    let unused =
        "remains unused files/desk/home with 1 file, files/desk/profiles/office with 1 file ";
    assert!(desk.contains(unused), "{out}");
    assert!(
        desk.contains("to the Trash files/desk/machines/Desk"),
        "{out}"
    );
    assert!(!mini.contains("remains unused"), "{out}");
}

fn pointing(user: &str, file: &str) -> FakeSystem {
    let config = format!("[machine.Mini]\n\n[machine.Desk]\n\n[profile.office]\n\n{user}");
    let sys = setup_as("Mini", &config);
    sys.add_file(Path::new("/repo/files/machines/Desk/.vimrc"), b"d\n");
    sys.add_file(&Path::new("/repo").join(file), b"<plist/>\n");
    sys
}

const PROFILE_FILE: &str = "files/machines/Desk/My Look.terminal";

fn users_of_a_file() -> [String; 5] {
    [
        format!("[machine.Mini.terminal]\nplist = \"{PROFILE_FILE}\"\n"),
        format!("[profile.office.terminal]\nplist = \"./{PROFILE_FILE}\"\n"),
        format!("[terminal]\nplist = \"{}\"\n", PROFILE_FILE.to_lowercase()),
        format!("[machine.Mini.defaults_whole]\n\"dev.t\" = \"{PROFILE_FILE}\"\n"),
        format!("[machine.Mini.wallpaper]\nsource = \"file\"\npath = \"{PROFILE_FILE}\"\n"),
    ]
}

#[test]
fn a_folder_with_a_file_another_section_uses_stays() {
    let file = Path::new("/repo").join(PROFILE_FILE);
    for user in users_of_a_file() {
        for (go, what) in [(true, "rename"), (false, "remove")] {
            let sys = pointing(&user, PROFILE_FILE);
            let (ctx, _) = load(&sys);
            let code = match go {
                true => rename(&ctx, "Desk", "Studio").unwrap(),
                false => remove(&ctx, "Desk").unwrap(),
            };
            assert_eq!(code, 0, "{what} {user}");
            assert!(sys.file(&file).is_some(), "{what} {user}");
            assert!(!sys.called("/usr/bin/trash"), "{what} {user}");
        }
    }
}

#[test]
fn a_file_only_the_removed_section_used_goes_with_its_folder() {
    let user = users_of_a_file()[0].replace("Mini", "Desk");
    let sys = pointing(&user, PROFILE_FILE);
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
    assert!(sys.file(&Path::new("/repo").join(PROFILE_FILE)).is_none());
}

#[test]
fn used_file_scenario() {
    if !crate::support::child() {
        return;
    }
    let users = users_of_a_file();
    let sys = pointing(&users[0], PROFILE_FILE);
    let (ctx, _) = load(&sys);
    remove(&ctx, "Desk").unwrap();
    println!("== own");
    let own = users[0].replace("Mini", "Desk");
    let sys = pointing(&own, PROFILE_FILE);
    let (ctx, _) = load(&sys);
    remove(&ctx, "Desk").unwrap();
    println!("== rename");
    let sys = pointing(&own, PROFILE_FILE);
    let (ctx, _) = load(&sys);
    rename(&ctx, "Desk", "Studio").unwrap();
}

#[test]
fn a_folder_that_stays_for_one_file_names_the_file_and_its_user() {
    let out = printed!("used_file_scenario");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let (first, rest) = out.split_once("== own").unwrap();
    let (own, renamed) = rest.split_once("== rename").unwrap();
    let stays = "files/machines/Desk remains, because";
    let used = format!("{stays} [machine.Mini] uses {PROFILE_FILE}");
    assert!(first.contains(&used), "{out}");
    assert!(own.contains("to the Trash files/machines/Desk"), "{out}");
    assert!(!own.contains("remains unused"), "{out}");
    let used = format!("{stays} [machine.Studio] uses {PROFILE_FILE}; copy what Studio needs");
    assert!(renamed.contains(&used), "{out}");
}

fn knows(sys: &FakeSystem, fleet: serde_json::Value) {
    sys.add_file(Path::new("/fleet.json"), fleet.to_string().as_bytes());
}

#[test]
fn a_new_name_does_not_inherit_the_trust_in_a_mac_that_had_it() {
    let line = "ssh-ed25519 AAAA heimr agent Spare";
    for fleet in [
        serde_json::json!({"trusted": {"Spare": "SHA256:old"}}),
        serde_json::json!({"trusted": {"Desk": "SHA256:a", "Spare": "SHA256:old"}}),
        serde_json::json!({"trusted": {"Desk": "SHA256:a"}, "deploy_keys": {"Spare": line}}),
        serde_json::json!({"seen": {"Spare": 7}}),
    ] {
        let sys = house("Mini");
        knows(&sys, fleet.clone());
        let (ctx, _) = load(&sys);
        let said = message(rename(&ctx, "Desk", "Spare"));
        assert!(said.contains("heimr fleet remove Spare"), "{fleet}: {said}");
        assert_eq!(text(&sys), HOUSE, "{fleet}");
    }
    let sys = house("Mini");
    let same = serde_json::json!({"trusted": {"Desk": "SHA256:a", "Spare": "SHA256:a"}});
    knows(&sys, same);
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Spare").unwrap(), 0);
}

#[test]
fn a_rename_goes_on_although_the_new_name_is_trusted_by_then() {
    let config = HOUSE.replace("machine.Desk", "machine.Spare");
    let sys = setup_as("Mini", &config);
    knows(
        &sys,
        serde_json::json!({"trusted": {"Spare": "SHA256:a"}, "seen": {"Desk": 7}}),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Spare").unwrap(), 0);
    let (ctx, _) = load(&sys);
    assert!(!remote::knows_mac(&ctx, "Desk").unwrap());
}

fn with_an_offer(notes: serde_json::Value) -> FakeSystem {
    let sys = house("Mini");
    knows(&sys, notes);
    sys
}

const DESK_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8g heimr agent Desk";

#[test]
fn offer_removed_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = with_an_offer(serde_json::json!({"offered_keys": {"Desk": [DESK_KEY]}}));
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 0);
    assert!(remote::knows_mac(&ctx, "Desk").unwrap());
}

#[test]
fn removing_a_mac_names_the_deploy_key_heimr_offered_for_it() {
    let out = printed!("offer_removed_scenario");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "heimr notes a deploy key for Desk, and it may still be on the Git host; `heimr fleet remove Desk` removes it";
    assert_eq!(flat.matches(way).count(), 1, "{out}");
}

#[test]
fn offer_renamed_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = with_an_offer(serde_json::json!({"offered_keys": {"Desk": [DESK_KEY]}}));
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Spare").unwrap(), 0);
    assert!(!remote::knows_mac(&ctx, "Desk").unwrap());
    assert!(remote::knows_mac(&ctx, "Spare").unwrap());
}

#[test]
fn a_rename_with_only_an_offer_shows_no_trust() {
    let out = printed!("offer_renamed_scenario");
    assert!(!out.contains("the report key trusted"), "{out}");
    let row = "deploy key  the one heimr notes for Desk here";
    assert!(out.contains(row), "{out}");
}

#[test]
fn trust_renamed_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = with_an_offer(serde_json::json!({"trusted": {"Desk": "SHA256:a"}}));
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Spare").unwrap(), 0);
}

#[test]
fn a_rename_of_a_trusted_mac_shows_the_trust() {
    let out = printed!("trust_renamed_scenario");
    assert!(
        out.contains("the report key trusted for Desk here"),
        "{out}"
    );
}

#[test]
fn a_new_name_does_not_inherit_a_host_key_for_unlock() {
    let hosts = Path::new("/Users/test/.ssh/known_hosts.heimr-unlock");
    let line = |name: &str, key: &str| format!("{} ssh-ed25519 {key}\n", power::unlock_alias(name));
    let sys = house("Mini");
    let before = line("Spare", "OLD") + &line("Desk", "DESK") + &line("Mini", "MINI");
    sys.add_file(hosts, before.as_bytes());
    let (ctx, _) = load(&sys);
    assert_eq!(rename(&ctx, "Desk", "Spare").unwrap(), 0);
    let after = line("Spare", "DESK") + &line("Mini", "MINI");
    assert_eq!(sys.file_text(hosts).unwrap(), after);
}

#[test]
fn known_name_scenario() {
    if !crate::support::child() {
        return;
    }
    let sys = house("Mini");
    knows(
        &sys,
        serde_json::json!({"trusted": {"Spare": "SHA256:old"}}),
    );
    let (ctx, _) = load(&sys);
    assert_eq!(add(&ctx, "Spare", &[], None).unwrap(), 0);
}

#[test]
fn a_section_for_a_name_this_mac_trusts_already_says_so() {
    let out = printed!("known_name_scenario");
    let way = "heimr fleet remove Spare --keep-section";
    assert!(out.contains(way), "{out}");
}

fn trash_scenario_of(config: &str, place: &str) {
    let sys = setup_as("Mini", config);
    sys.add_file(Path::new(&format!("/repo/{place}/.vimrc")), b"x\n");
    sys.fail_once(&format!("/usr/bin/trash -s /repo/{place}"));
    let (ctx, _) = load(&sys);
    assert_eq!(remove(&ctx, "Desk").unwrap(), 1);
}

#[test]
fn unreachable_leftover_scenario() {
    if child() {
        let own = "[machine.Mini]\n\n[machine.Desk]\nfiles.dir = \"desk/home\"\n";
        trash_scenario_of(own, "desk/machines/Desk");
    }
}

#[test]
fn reachable_leftover_scenario() {
    if child() {
        let usual = "[machine.Mini]\n\n[machine.Desk]\n";
        trash_scenario_of(usual, "files/machines/Desk");
    }
}

#[test]
fn a_leftover_folder_nothing_names_any_more_is_left_to_the_person() {
    let flat = |out: String| out.split_whitespace().collect::<Vec<_>>().join(" ");
    let out = flat(printed!("unreachable_leftover_scenario"));
    assert!(out.contains("so delete it by hand"), "{out}");
    assert!(!out.contains("tries again"), "{out}");
    let out = flat(printed!("reachable_leftover_scenario"));
    assert!(
        out.contains("`heimr machine remove Desk` tries again"),
        "{out}"
    );
}

#[test]
fn files_that_wait_scenario() {
    if child() {
        let sys = setup_as("Mini", "[machine.Mini]\n\n[machine.Desk]\n");
        sys.add_file(Path::new("/repo/files/machines/Studio/.own"), b"x\n");
        let (ctx, _) = load(&sys);
        assert_eq!(rename(&ctx, "Desk", "Studio").unwrap(), 0);
    }
}

#[test]
fn files_waiting_under_the_new_name_are_named() {
    let out = printed!("files_that_wait_scenario");
    assert!(
        out.contains("files/machines/Studio already holds 1 file, and Studio receives them"),
        "{out}"
    );
}

#[test]
fn a_new_mac_gets_no_two_profiles_that_clash_over_the_battery() {
    let config = "[profile.server.headless]\nsleep = 0\n\n[profile.laptop.system]\nbattery_sleep = 10\n\n[machine.Desk]\n";
    let sys = setup_as("Desk", config);
    let (ctx, _) = load(&sys);
    let said = message(add(&ctx, "Air", &["server", "laptop"], None));
    assert!(
        said.contains("machine Air: headless sleep also sets"),
        "{said}"
    );
    assert_eq!(text(&sys), config);
    assert_eq!(add(&ctx, "Air", &["server"], None).unwrap(), 0);
}
