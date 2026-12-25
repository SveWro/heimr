use crate::support::{child, load, printed, row_status, setup_as};
use heimr::commands;
use heimr::commands::{ApplyOptions, StatusOptions};
use heimr::model::Status;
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
