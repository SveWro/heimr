use crate::support::{child, load, printed, row_status, setup_as};
use heimr::commands;
use heimr::commands::{ApplyOptions, StatusOptions};
use heimr::model::Status;
use heimr::system::System;
use std::path::Path;

#[test]
fn sudo_touch_id() {
    use heimr::areas::sudo::{has_touch_id, with_touch_id};
    let template = "# sudo_local: local config file\n# uncomment following line to enable Touch ID for sudo\n#auth       sufficient     pam_tid.so\n";
    let built = with_touch_id(template);
    assert!(has_touch_id(&built));
    assert!(built.contains("# uncomment following line"), "{built}");
    assert!(!built.contains("#auth"), "{built}");
    assert!(has_touch_id(&with_touch_id(
        "auth       optional       pam_reattach.so\n"
    )));
    assert_eq!(with_touch_id(&built), built, "idempotent");

    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    let (ctx, mut state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("sudo"), None).unwrap();
    assert_eq!(row_status(&rows, "sudo/touch_id"), Status::New);
    assert!(rows[0].entry.needs_root);
    let code = commands::apply(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        ApplyOptions::default().all(true).yes(true),
    )
    .unwrap();
    assert_eq!(code, 1, "without a terminal, heimr skips the root work");
    assert!(!sys.called("/usr/bin/sudo -n /usr/bin/tee"));
    sys.add_file(Path::new("/etc/pam.d/sudo_local"), built.as_bytes());
    let rows = commands::collect(&ctx, &state, Some("sudo"), None).unwrap();
    assert_eq!(row_status(&rows, "sudo/touch_id"), Status::InSync);
}

#[test]
fn touch_id_is_written_after_the_line_tmux_needs() {
    use heimr::areas::sudo::with_touch_id;
    let commented = "#auth       sufficient     pam_tid.so\n";
    let active = "auth       sufficient     pam_tid.so\n";
    let reattach = "auth       optional       /opt/homebrew/lib/pam/pam_reattach.so\n";
    assert_eq!(
        with_touch_id(&format!("{commented}{reattach}")),
        format!("{commented}{reattach}{active}")
    );
    assert_eq!(
        with_touch_id(&format!("{reattach}{commented}")),
        format!("{reattach}{active}")
    );
    assert_eq!(
        with_touch_id(&format!("{commented}#{reattach}")),
        format!("{active}#{reattach}")
    );
}

#[test]
fn touch_id_drops_cached_sudo_credentials_after_writing() {
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let _ = commands::apply(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        ApplyOptions::default().all(true).yes(true),
    );
    let calls = sys.calls();
    let written = calls
        .iter()
        .position(|c| c.starts_with("/usr/bin/sudo -n /usr/bin/tee"))
        .expect("sudo_local was written");
    let dropped = calls
        .iter()
        .rposition(|c| c == "/usr/bin/sudo -k")
        .expect("sudo -k dropped the cached credentials");
    assert!(written < dropped, "{calls:?}");
}

#[test]
fn touch_id_turned_off_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    let (ctx, mut state) = load(&sys);
    state.set("sudo/touch_id", "present".to_string());
    let rows = commands::collect(&ctx, &state, Some("sudo"), None).unwrap();
    assert_eq!(row_status(&rows, "sudo/touch_id"), Status::Capture);
    let options = StatusOptions::default();
    commands::status(&ctx, &mut state, Some("sudo"), None, options).unwrap();
    let options = commands::PlanOptions::default();
    let name = Some("touch_id");
    commands::plan(&ctx, &mut state, Some("sudo"), name, options).unwrap();
}

#[test]
fn status_names_the_way_to_leave_touch_id_off() {
    let out = printed!("touch_id_turned_off_scenario");
    assert!(!out.contains("heimr capture"), "{out}");
    assert!(out.contains("set [sudo] touch_id = false"), "{out}");
    assert!(out.contains("heimr apply sudo touch_id"), "{out}");
    assert!(out.contains("tee"), "{out}");
}

#[test]
fn new_touch_id_scenario() {
    if !child() {
        return;
    }
    let sys = setup_as("TestMac", "[machine.TestMac]\n\n[sudo]\ntouch_id = true\n");
    let (ctx, mut state) = load(&sys);
    commands::status(
        &ctx,
        &mut state,
        Some("sudo"),
        None,
        StatusOptions::default(),
    )
    .unwrap();
}

#[test]
fn status_does_not_suggest_capturing_touch_id() {
    let out = printed!("new_touch_id_scenario");
    assert!(out.contains("heimr apply sudo --all"), "{out}");
    assert!(!out.contains("heimr capture"), "{out}");
}

const LOCAL: &str = "/etc/pam.d/sudo_local";
const TEMPLATE: &str = "# sudo_local: local config file which survives system update and is included for sudo\n# uncomment following line to enable Touch ID for sudo\n#auth       sufficient     pam_tid.so\n";
const TEE: &str = "/usr/bin/sudo -n /usr/bin/tee /etc/pam.d/sudo_local";
const RM: &str = "/usr/bin/sudo -n /bin/rm /etc/pam.d/sudo_local";
const ON: &str = "[sudo]\ntouch_id = true\n\n[machine.TestMac]\n";

fn touch_mac(config: &str, local: Option<&str>) -> heimr::fake::FakeSystem {
    let sys = setup_as("TestMac", config);
    sys.add_file(
        Path::new("/etc/pam.d/sudo_local.template"),
        TEMPLATE.as_bytes(),
    );
    if let Some(text) = local {
        sys.add_file(Path::new(LOCAL), text.as_bytes());
    }
    for line in [
        "/usr/bin/sudo -n true",
        "/usr/bin/sudo -k",
        TEE,
        "/usr/bin/sudo -n /usr/sbin/chown root:wheel /etc/pam.d/sudo_local",
        "/usr/bin/sudo -n /bin/chmod 644 /etc/pam.d/sudo_local",
    ] {
        sys.set_output(line, 0, "");
    }
    sys
}

fn config(sys: &heimr::fake::FakeSystem) -> String {
    sys.file_text(Path::new("/repo/heimr.toml")).unwrap()
}

fn switch(sys: &heimr::fake::FakeSystem, on: bool, terminal: bool) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.terminal = terminal;
    if on {
        commands::sudo_on(&ctx, &mut state, true).unwrap()
    } else {
        commands::sudo_off(&ctx, &mut state, true).unwrap()
    }
}

#[test]
fn turning_touch_id_off_removes_a_file_with_nothing_else_in_it() {
    let built = heimr::areas::sudo::with_touch_id(TEMPLATE);
    let sys = touch_mac(ON, Some(&built));
    assert_eq!(switch(&sys, false, true), 0);
    assert!(!sys.exists(Path::new(LOCAL)));
    assert!(sys.called(RM));
    let config = config(&sys);
    assert!(config.contains("[machine.TestMac.sudo]"), "{config}");
    assert!(config.starts_with("[sudo]\ntouch_id = true"), "{config}");
    let (ctx, _) = load(&sys);
    assert!(!ctx.desired.sudo_touch_id);
}

#[test]
fn turning_touch_id_off_keeps_the_other_lines() {
    let own = "# mine\nauth       optional       /opt/homebrew/lib/pam/pam_reattach.so\n";
    let sys = touch_mac(
        ON,
        Some(&format!("{own}auth       sufficient     pam_tid.so\n")),
    );
    sys.set_file_after(TEE, Path::new(LOCAL), own.as_bytes());
    assert_eq!(switch(&sys, false, true), 0);
    assert_eq!(sys.file_text(Path::new(LOCAL)).unwrap(), own);
    assert_eq!(sys.input_of(TEE).as_deref(), Some(own.as_bytes()));
    assert!(!sys.called(RM));

    let sys = touch_mac(ON, Some("# mine\nauth sufficient pam_tid.so\n"));
    sys.set_file_after(TEE, Path::new(LOCAL), b"# mine\n");
    assert_eq!(switch(&sys, false, true), 0);
    assert_eq!(sys.file_text(Path::new(LOCAL)).unwrap(), "# mine\n");
}

#[test]
fn touch_id_counts_as_off_only_after_the_file_shows_it() {
    let line = "# mine\nauth       sufficient     pam_tid.so\n";
    let sys = touch_mac(ON, Some(line));
    assert_eq!(switch(&sys, false, true), 1);
    assert_eq!(config(&sys), ON);

    let sys = touch_mac(ON, Some("auth sufficient pam_tid.so\n"));
    sys.set_output(RM, 0, "");
    assert_eq!(switch(&sys, false, true), 1);
    assert_eq!(config(&sys), ON);
}

#[test]
fn turning_touch_id_off_needs_a_terminal_and_the_rights() {
    let line = "auth sufficient pam_tid.so\n";
    let sys = touch_mac(ON, Some(line));
    assert_eq!(switch(&sys, false, false), 2);
    assert!(!sys.called("/usr/bin/sudo"));
    assert_eq!(sys.file_text(Path::new(LOCAL)).unwrap(), line);
    assert_eq!(config(&sys), ON);

    sys.set_output("/usr/bin/sudo -n true", 1, "");
    assert_eq!(switch(&sys, false, true), 1);
    assert_eq!(sys.file_text(Path::new(LOCAL)).unwrap(), line);
    assert_eq!(config(&sys), ON);
}

#[test]
fn a_sudo_local_changed_during_the_password_question_stays() {
    let line = "auth sufficient pam_tid.so\n";
    let now = format!("auth required pam_guard.so\n{line}");
    for before in [line.to_string(), format!("# mine\n{line}")] {
        let sys = touch_mac(ON, Some(&before));
        sys.set_file_after("/usr/bin/sudo -n true", Path::new(LOCAL), now.as_bytes());
        assert_eq!(switch(&sys, false, true), 1);
        assert!(!sys.called(RM), "{:?}", sys.calls());
        assert!(!sys.called(TEE), "{:?}", sys.calls());
        assert_eq!(sys.file_text(Path::new(LOCAL)).unwrap(), now);
        assert_eq!(config(&sys), ON);
    }
}

#[test]
fn a_sudo_local_that_lost_a_line_while_it_was_written_is_no_success() {
    let guard = "auth       required       pam_guard.so\n";
    let sys = touch_mac(ON, Some(guard));
    let cut = "auth       sufficient     pam_tid.so\n";
    sys.set_file_after(TEE, Path::new(LOCAL), cut.as_bytes());
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let options = ApplyOptions::default().all(true).yes(true);
    let done = commands::apply(&ctx, &mut state, Some("sudo"), None, options);
    let why = done.unwrap_err().to_string();
    assert!(why.contains("/etc/pam.d/sudo_local"), "{why}");
    let sent = sys.input_of(TEE).unwrap();
    assert_eq!(String::from_utf8(sent).unwrap(), format!("{guard}{cut}"));
}

#[test]
fn a_linked_sudo_local_stays_as_it_is() {
    let sys = touch_mac(ON, None);
    sys.add_symlink(Path::new(LOCAL), b"auth sufficient pam_tid.so\n");
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let error = commands::sudo_off(&ctx, &mut state, true).unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(!sys.called("/usr/bin/sudo"));
}

#[test]
fn touch_id_off_without_a_line_only_changes_the_repository() {
    let config_text = "[machine.TestMac.sudo]\ntouch_id = true\n";
    let sys = touch_mac(config_text, None);
    assert_eq!(switch(&sys, false, false), 0);
    assert!(!config(&sys).contains("touch_id"), "{}", config(&sys));
    assert!(!sys.called("/usr/bin/sudo"));
}

#[test]
fn turning_touch_id_on_writes_the_line_and_the_key() {
    let sys = touch_mac("[machine.TestMac]\n", None);
    let built = heimr::areas::sudo::with_touch_id(TEMPLATE);
    sys.set_file_after(TEE, Path::new(LOCAL), built.as_bytes());
    assert_eq!(switch(&sys, true, false), 2);
    assert_eq!(config(&sys), "[machine.TestMac]\n");
    assert_eq!(switch(&sys, true, true), 0);
    assert_eq!(sys.input_of(TEE).as_deref(), Some(built.as_bytes()));
    let (ctx, state) = load(&sys);
    assert!(ctx.desired.sudo_touch_id);
    let rows = commands::collect(&ctx, &state, Some("sudo"), None).unwrap();
    assert_eq!(row_status(&rows, "sudo/touch_id"), Status::InSync);
}

const BARE: &str = "[machine.TestMac]\n";

#[test]
fn the_key_is_stored_only_after_the_mac_has_the_line() {
    let turn_on = |sys: &heimr::fake::FakeSystem| {
        let (mut ctx, mut state) = load(sys);
        ctx.terminal = true;
        commands::sudo_on(&ctx, &mut state, true)
    };
    let sys = touch_mac(BARE, None);
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    assert_ne!(turn_on(&sys).ok(), Some(0));
    assert_eq!(config(&sys), BARE, "no rights");

    let sys = touch_mac(BARE, None);
    sys.set_output_full(TEE, 1, "", "tee: Operation not permitted\n");
    assert_ne!(turn_on(&sys).ok(), Some(0));
    assert_eq!(config(&sys), BARE, "nobody allowed it");

    let sys = touch_mac(BARE, None);
    assert_ne!(turn_on(&sys).ok(), Some(0));
    assert_eq!(config(&sys), BARE, "the file is still without the line");

    let broken = format!("{BARE}[machine.TestMac.dockk]\n");
    let sys = touch_mac(&broken, None);
    assert_ne!(turn_on(&sys).ok(), Some(0));
    assert_eq!(config(&sys), broken, "a repository with a problem");
    assert!(!sys.called(TEE));
}

#[test]
fn while_macos_waits_for_an_answer_the_repository_has_no_key_yet() {
    let sys = touch_mac(BARE, None);
    let built = heimr::areas::sudo::with_touch_id(TEMPLATE);
    sys.set_file_after(TEE, Path::new(LOCAL), built.as_bytes());
    assert_eq!(switch(&sys, true, true), 0);
    let calls = sys.calls();
    let at = |part: &str| calls.iter().position(|c| c.contains(part));
    let (wrote, stored) = (at(TEE).unwrap(), at("heimr.toml.tmp").unwrap());
    assert!(wrote < stored, "{calls:?}");
    assert!(config(&sys).contains("touch_id = true"));
}

#[test]
fn a_file_heimr_cannot_keep_byte_for_byte_stays_untouched() {
    for repo in [BARE, ON] {
        let sys = touch_mac(repo, None);
        sys.add_file(Path::new(LOCAL), b"# f\xe4r mich\n");
        let (mut ctx, mut state) = load(&sys);
        ctx.terminal = true;
        let error = commands::sudo_on(&ctx, &mut state, true).unwrap_err();
        assert!(error.to_string().contains("not UTF-8"), "{error}");
        let options = ApplyOptions::default().all(true).yes(true);
        let done = commands::apply(&ctx, &mut state, Some("sudo"), None, options);
        assert_eq!(done.is_err(), repo == ON);
        assert!(!sys.called("/usr/bin/sudo"));
        assert_eq!(config(&sys), repo);
    }
}

#[test]
fn turning_touch_id_on_writes_through_no_link() {
    let sys = touch_mac(BARE, None);
    sys.add_symlink(Path::new(LOCAL), b"# managed\n");
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    let error = commands::sudo_on(&ctx, &mut state, true).unwrap_err();
    assert!(error.to_string().contains("symbolic link"), "{error}");
    assert!(!sys.called("/usr/bin/sudo"));
    assert_eq!(config(&sys), BARE);
}

#[test]
fn own_line_scenario() {
    if !child() {
        return;
    }
    let sys = touch_mac(BARE, None);
    sys.add_file(
        Path::new("/etc/pam.d/sudo"),
        b"auth sufficient pam_tid.so\n",
    );
    println!("exit {}", switch(&sys, false, true));
}

#[test]
fn touch_id_does_not_count_as_off_while_another_file_asks_for_it() {
    let out = printed!("own_line_scenario");
    assert!(out.contains("still asks for Touch ID"), "{out}");
    assert!(!out.contains("is not on."), "{out}");
    assert!(out.contains("exit 1"), "{out}");
}

#[test]
fn turning_touch_id_on_where_it_is_on_only_stores_the_key() {
    let sys = touch_mac(
        "[sudo]\ntouch_id = true\n\n[machine.TestMac.sudo]\ntouch_id = false\n",
        Some("auth sufficient pam_tid.so\n"),
    );
    assert_eq!(switch(&sys, true, false), 0);
    assert!(!config(&sys).contains("false"), "{}", config(&sys));
    assert!(!sys.called("/usr/bin/sudo"));
}

#[test]
fn touch_id_questions_scenario() {
    if !child() {
        return;
    }
    let sys = touch_mac(ON, Some("auth sufficient pam_tid.so\n"));
    sys.set_answers(&["n"]);
    let (mut ctx, mut state) = load(&sys);
    ctx.terminal = true;
    assert_eq!(commands::sudo_off(&ctx, &mut state, false).unwrap(), 2);
    assert!(sys.exists(Path::new(LOCAL)));
    assert_eq!(config(&sys), ON);
    println!("no person");
    sys.set_answers(&[]);
    assert_eq!(commands::sudo_off(&ctx, &mut state, false).unwrap(), 2);
    println!("own line");
    sys.add_file(
        Path::new("/etc/pam.d/sudo"),
        b"auth sufficient pam_tid.so\n",
    );
    assert_eq!(commands::sudo_off(&ctx, &mut state, true).unwrap(), 1);
}

#[test]
fn turning_touch_id_off_shows_what_goes_and_asks() {
    let out = printed!("touch_id_questions_scenario");
    assert!(out.contains("sudo_local is deleted"), "{out}");
    assert!(
        out.contains("touch_id = false in machine:TestMac of heimr.toml"),
        "{out}"
    );
    assert!(out.contains("--yes"), "{out}");
    assert!(out.contains("still asks for Touch ID"), "{out}");
}

const CHOWN: &str = "/usr/bin/sudo -n /usr/sbin/chown root:wheel /etc/pam.d/sudo_local";
const CHMOD: &str = "/usr/bin/sudo -n /bin/chmod 644 /etc/pam.d/sudo_local";

fn half_done(on: bool, step: &str) {
    let line = "# mine\nauth       sufficient     pam_tid.so\n";
    let (repo, local) = if on { (BARE, None) } else { (ON, Some(line)) };
    let sys = touch_mac(repo, local);
    let new = match on {
        true => heimr::areas::sudo::with_touch_id(TEMPLATE),
        false => "# mine\n".to_string(),
    };
    sys.set_file_after(TEE, Path::new(LOCAL), new.as_bytes());
    sys.set_output_full(step, 1, "", "chown: disk shows no\n");
    assert_eq!(switch(&sys, on, true), 1);
    let kept = config(&sys);
    if on {
        assert_eq!(kept, BARE);
        assert_eq!(switch(&sys, true, true), 0);
        assert!(config(&sys).contains("touch_id = true"));
    } else {
        assert!(kept.contains("touch_id = false"), "{kept}");
    }
}

#[test]
fn half_on_child() {
    if child() {
        half_done(true, CHOWN);
    }
}

#[test]
fn half_off_child() {
    if child() {
        half_done(false, CHMOD);
    }
}

#[test]
fn stopped_while_macos_asks_scenario() {
    if !child() {
        return;
    }
    let line = "# mine\nauth       sufficient     pam_tid.so\n";
    for (repo, local, on) in [(BARE, None, true), (ON, Some(line), false)] {
        let sys = touch_mac(repo, local);
        sys.set_program("/usr/bin/sudo", |args| {
            if !args.contains(&"/usr/bin/tee") {
                return heimr::system::Output::text(0, "", "");
            }
            println!("MACOS ASKS");
            heimr::system::Output::text(1, "", REFUSED)
        });
        assert_eq!(switch(&sys, on, true), 1);
        println!("====");
    }
}

#[test]
fn heimr_says_before_macos_asks_what_a_later_yes_does() {
    let out = flat(printed!("stopped_while_macos_asks_scenario"));
    let start = out.find("if macOS asks").unwrap();
    let parts: Vec<&str> = out[start..].split("====").collect();
    let later =
        "if heimr is stopped before the answer and the permission is given later, macOS still makes the change";
    for (part, back) in [(parts[0], true), (parts[1], false)] {
        let (before, _) = part.split_once("MACOS ASKS").unwrap();
        assert!(before.contains(later), "{part}");
        let way = "and `heimr sudo off` reverts it";
        assert_eq!(before.contains(way), back, "{part}");
    }
}

fn flat(out: String) -> String {
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn a_failed_owner_or_mode_does_not_turn_the_answer_around() {
    let on = flat(printed!("half_on_child"));
    for part in [
        "the line for Touch ID is in /etc/pam.d/sudo_local, but heimr could not finish the file",
        "only its owner and mode are missing",
        "`sudo chown root:wheel /etc/pam.d/sudo_local`",
        "Touch ID for sudo was on already",
    ] {
        assert!(on.contains(part), "{part}: {on}");
    }
    assert!(!on.contains("is not on"), "{on}");
    let off = flat(printed!("half_off_child"));
    for part in [
        "Touch ID for sudo is off, but /etc/pam.d/sudo_local is not finished",
        "only its mode is missing",
        "`sudo chmod 644 /etc/pam.d/sudo_local`",
    ] {
        assert!(off.contains(part), "{part}: {off}");
    }
    assert!(!off.contains("remains on"), "{off}");
    assert!(!off.contains("chown root"), "{off}");
}

const REFUSED: &str = "tee: /etc/pam.d/sudo_local: Operation not permitted\n";

#[test]
fn refused_child() {
    if !child() {
        return;
    }
    let line = "auth       sufficient     pam_tid.so\n";
    let mine = format!("# mine\n{line}");
    for (on, local, id) in [
        (true, None, "com.apple.Terminal"),
        (false, Some(mine.as_str()), "com.googlecode.iterm2"),
        (false, Some(line), "x; rm -r y"),
    ] {
        println!("== {on}");
        let sys = touch_mac(if on { BARE } else { ON }, local);
        sys.set_variable("__CFBundleIdentifier", id);
        for step in [TEE, RM] {
            sys.set_output_full(step, 1, "", REFUSED);
        }
        assert_eq!(switch(&sys, on, true), 1);
        assert_eq!(config(&sys), if on { BARE } else { ON });
    }
    println!("== torn");
    let sys = touch_mac(BARE, None);
    sys.set_file_after(TEE, Path::new(LOCAL), b"");
    sys.set_output_full(TEE, 1, "", "tee: No space left on device\n");
    assert_eq!(switch(&sys, true, true), 1);
}

#[test]
fn a_refusal_macos_remembers_names_the_command_that_brings_the_question_back() {
    let out = flat(printed!("refused_child"));
    let reset = "tccutil reset SystemPolicySysAdminFiles";
    for part in [
        format!("`{reset} com.apple.Terminal`"),
        format!("`{reset} com.googlecode.iterm2`"),
        format!("`{reset}` makes it ask again, for every app"),
        "removing /etc/pam.d/sudo_local failed (exit 1): tee: /etc/pam.d/sudo_local: Operation not permitted; macOS may be configured not to let".into(),
        "once nothing is in the way, `heimr sudo on` tries again".into(),
        "the file was changed anyway".into(),
    ] {
        assert!(out.contains(&part), "{part}: {out}");
    }
    assert_eq!(
        out.matches("Touch ID for sudo remains on").count(),
        2,
        "{out}"
    );
    assert!(!out.contains("rm -r"), "{out}");
}

#[test]
fn locked_child() {
    if !child() {
        return;
    }
    let line = "auth       sufficient     pam_tid.so\n";
    let flags = |path: &str| format!("/usr/bin/stat -f %Sf {path}");
    for (on, path, set) in [
        (true, LOCAL, "uchg,hidden\n"),
        (false, LOCAL, "schg,uappnd\n"),
        (true, "/etc/pam.d", "uchg\n"),
        (false, LOCAL, "hidden\n"),
    ] {
        println!("== {on} {set}");
        let local = (!on).then_some(line);
        let sys = touch_mac(if on { BARE } else { ON }, local);
        sys.set_output(&flags(path), 0, set);
        for step in [TEE, RM] {
            sys.set_output_full(step, 1, "", REFUSED);
        }
        assert_eq!(switch(&sys, on, true), 1);
    }
}

#[test]
fn a_locked_file_is_not_taken_for_a_refusal_of_macos() {
    let out = flat(printed!("locked_child"));
    for part in [
        "writing /etc/pam.d/sudo_local failed, because /etc/pam.d/sudo_local is locked (uchg); `sudo chflags nouchg /etc/pam.d/sudo_local` unlocks it",
        "removing /etc/pam.d/sudo_local failed, because /etc/pam.d/sudo_local is locked (schg, uappnd); `sudo chflags noschg,nouappnd /etc/pam.d/sudo_local`",
        "because /etc/pam.d is locked (uchg); `sudo chflags nouchg /etc/pam.d` unlocks it",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    let last = out.split("== false hidden").nth(1).unwrap();
    assert!(last.contains("Operation not permitted; macOS may"), "{out}");
    assert_eq!(
        out.matches("tccutil").count(),
        last.matches("tccutil").count()
    );
}
