use crate::support::*;
use heimr::fake::FakeSystem;
use heimr::login_items::{parse, show, Asks, Kind, Options, Runs};

const DUMP: &str = "/usr/bin/sudo -n /usr/bin/sfltool dumpbtm";

const LISTED: &str = "\
========================
 Records for UID -2 : FFFFEEEE-DDDD-CCCC-BBBB-AAAAFFFFFFFE
========================

 ServiceManagement migrated: true

 Items:

 #1:
                 UUID: 00000000-0000-0000-0000-000000000001
                 Name: com.example.harbor.helper
       Developer Name: Harbor Labs
      Team Identifier: ABCDE12345
                 Type: legacy daemon (0x10010)
                Flags: [ legacy ] (0x1)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 16.com.example.harbor.helper
                  URL: /Library/LaunchDaemons/com.example.harbor.helper.plist
    Parent Identifier: 2.com.example.harbor

 #2:
                 UUID: 00000000-0000-0000-0000-000000000002
                 Name: open
       Developer Name: Screen Corp
                 Type: legacy agent (0x10008)
          Disposition: [enabled, allowed, not notified] (0x3)
           Identifier: 8.com.example.screen

========================
 Records for UID 501 : 00000000-0000-0000-0000-0000000001F5
========================

 Items:

 #1:
                 UUID: 00000000-0000-0000-0000-000000000003
                 Name: Harbor
       Developer Name: Harbor Labs
                 Type: app (0x2)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 2.com.example.harbor
  Embedded Item Identifiers:
    #1: 4.com.example.harbor.menu

 #2:
                 UUID: 00000000-0000-0000-0000-000000000004
                 Name: Editor
       Developer Name: (null)
                 Type: app (0x2)
          Disposition: [disabled, allowed, not notified] (0x2)
           Identifier: 2.com.example.editor

 #3:
                 UUID: 00000000-0000-0000-0000-000000000005
                 Name: HarborMenu
       Developer Name: (null)
                 Type: login item (0x4)
          Disposition: [enabled, disallowed, notified] (0x9)
           Identifier: 4.com.example.harbor.menu
    Parent Identifier: 2.com.example.harbor

 #4:
                 UUID: 00000000-0000-0000-0000-000000000006
                 Name: open
       Developer Name: Screen Corp
                 Type: legacy agent (0x10008)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 8.com.example.screen

 #5:
                 UUID: 00000000-0000-0000-0000-000000000007
                 Name: Acme
       Developer Name: (null)
                 Type: developer (0x20)
          Disposition: [disabled, allowed, not notified] (0x2)
           Identifier: Acme

 #6:
                 UUID: 00000000-0000-0000-0000-000000000008
                 Name: (null)
       Developer Name: (null)
                 Type: background tasks (0x2000)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 8192.com.example.acme
    Parent Identifier: Acme

 #7:
                 UUID: 00000000-0000-0000-0000-000000000009
                 Name: Preview.appex
       Developer Name: (null)
                 Type: quicklook (0x800)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 2048.com.example.preview

========================
 Records for UID 502 : 00000000-0000-0000-0000-0000000001F6
========================

 Items:

 #1:
                 UUID: 00000000-0000-0000-0000-00000000000A
                 Name: Somebody
       Developer Name: (null)
                 Type: app (0x2)
          Disposition: [enabled, allowed, notified] (0xb)
           Identifier: 2.com.example.other
";

fn mac(listed: &str) -> FakeSystem {
    let sys = FakeSystem::new("Air");
    sys.set_output("/usr/bin/sudo -n true", 0, "");
    sys.set_output("/usr/bin/sudo -k", 0, "");
    sys.set_output(DUMP, 0, listed);
    sys.set_output("id -u", 0, "501\n");
    sys
}

#[test]
fn the_list_holds_what_opens_at_login_and_what_runs_behind() {
    let items = parse(LISTED, "501").unwrap();
    let rows: Vec<_> = items
        .iter()
        .map(|i| {
            let maker = i.developer.as_deref().unwrap_or("-");
            (i.runs, i.name.as_str(), maker, i.kind, i.enabled)
        })
        .collect();
    use Runs::{AtLogin, Background};
    assert_eq!(
        rows,
        [
            (AtLogin, "Harbor", "Harbor Labs", Kind::App, true),
            (
                Background,
                "com.example.acme",
                "Acme",
                Kind::BackgroundTasks,
                true
            ),
            (
                Background,
                "com.example.harbor.helper",
                "Harbor Labs",
                Kind::Daemon,
                true
            ),
            (
                Background,
                "HarborMenu",
                "Harbor Labs",
                Kind::LoginItem,
                false
            ),
            (Background, "open", "Screen Corp", Kind::Agent, true),
        ]
    );
}

#[test]
fn an_account_without_a_section_is_unread() {
    assert_eq!(parse(LISTED, "503"), None);
    assert_eq!(parse(LISTED, ""), None);
}

#[test]
fn an_empty_section_is_an_empty_list() {
    let rule = "=".repeat(24);
    let text = format!("{rule}\n Records for UID 501 : X\n{rule}\n\n Items:\n");
    assert_eq!(parse(&text, "501"), Some(Vec::new()));
}

#[test]
fn another_form_of_the_output_is_unread() {
    for (from, to) in [
        ("Records for UID", "Entries of user"),
        ("(0x9)", "[9]"),
        ("(0x9)", "(0xzz)"),
        ("(0x9)", "(0x11111111111111111)"),
        ("Type: login item (0x4)", "Class: login item (0x4)"),
        (
            "          Disposition: [enabled, disallowed, notified] (0x9)\n",
            "",
        ),
        ("                 Name: HarborMenu\n", ""),
        ("           Identifier: 4.com.example.harbor.menu\n", ""),
        (" #3:", " #4:"),
        ("UID 502", "UID 501"),
        ("========================\n\n Items:", "\n Items:"),
        (
            "                 UUID: 00000000-0000-0000-0000-000000000005\n",
            "",
        ),
    ] {
        assert!(LISTED.contains(from), "{from}");
        assert_eq!(
            parse(&LISTED.replacen(from, to, 9), "501"),
            None,
            "{from} {to}"
        );
    }
    for garbage in [
        "",
        "\n\n",
        "{}",
        " #1:\n",
        "\u{0}\u{1}",
        "Records for UID 501",
    ] {
        assert!(
            parse(garbage, "501").unwrap_or_default().is_empty(),
            "{garbage:?}"
        );
    }
}

#[test]
fn a_name_with_line_breaks_cannot_add_or_change_an_item() {
    for name in [
        "Harbor\n #2:\n Name: Fake\n Type: x (2)\n Disposition: y (3)\n Identifier: 2.fake",
        "Harbor\n          Disposition: [enabled] (0x3)",
        "Harbor\n Records for UID 501 : X",
        "Harbor\n Records for UID 999 : X",
        "Harbor\n Parent Identifier: 8.com.example.screen",
        "Harbor\n UUID: 1",
        "Harbor\n Type: developer (0x20)\n Disposition: x (0x2)\n Identifier: a\n Records for UID 999 : X\n #1:\n Name: a\n Type: x (0x20)\n Disposition: x (0x2)\n Identifier: a\n #2:\n Name: b",
    ] {
        let text = LISTED.replace("Name: Harbor\n", &format!("Name: {name}\n"));
        assert_eq!(parse(&text, "501"), None, "{name:?}");
    }
}

#[test]
fn shown_scenario() {
    if !child() {
        return;
    }
    let sys = mac(&LISTED.replace("Name: HarborMenu", "Name: Harbor\u{1b}[31mMenu\u{202e}"));
    println!("code {}", show(&sys, Options::default()).unwrap());
    let json = Options {
        json: true,
        ..Options::default()
    };
    println!("code {}", show(&sys, json).unwrap());
}

#[test]
fn the_table_names_the_place_to_change_them() {
    let out = printed!("shown_scenario");
    assert!(out.contains("NAME"), "{out}");
    assert!(out.contains("Login Items & Extensions"), "{out}");
    assert!(out.contains("heimr only shows this list"), "{out}");
    assert!(!out.contains("macOS lets"), "{out}");
    assert!(
        out.contains("1 app opens at login, 3 programs may run in the background; 1 switched off."),
        "{out}"
    );
    assert!(out.contains("\"runs\": \"at-login\""), "{out}");
    assert!(out.contains("\"kind\": \"background-tasks\""), "{out}");
    assert!(!out.contains('\u{1b}'), "{out}");
    let table = out.split("code 0").next().unwrap();
    assert!(!table.contains('\u{202e}'), "{table}");
}

#[test]
fn unread_scenario() {
    if !child() {
        return;
    }
    let sys = mac("something new\n");
    println!("form {}", show(&sys, Options::default()).unwrap());
    sys.set_output_full(DUMP, 1, "", "authorization failed\nmore\n");
    println!("failed {}", show(&sys, Options::default()).unwrap());
    sys.set_output(DUMP, 0, vec![b'x'; 9 * 1024 * 1024]);
    println!("large {}", show(&sys, Options::default()).unwrap());
    sys.hang(DUMP);
    println!("late {}", show(&sys, Options::default()).unwrap());
    let given_back = sys
        .calls()
        .iter()
        .filter(|c| *c == "/usr/bin/sudo -k")
        .count();
    println!("given back {given_back}");
}

#[test]
fn output_that_cannot_be_used_is_an_error_with_its_reason() {
    let out = printed!("unread_scenario");
    assert_eq!(
        out.matches("The login items could not be read").count(),
        4,
        "{out}"
    );
    for line in ["form 1", "failed 1", "large 1", "late 1", "given back 4"] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("does not support this form of sfltool's output"),
        "{out}"
    );
    assert!(
        flat.contains("dumpbtm failed: authorization failed;"),
        "{out}"
    );
    assert!(flat.contains("more than 8 MiB"), "{out}");
}

#[test]
fn rights_scenario() {
    if !child() {
        return;
    }
    let sys = mac(LISTED);
    sys.set_output("/usr/bin/sudo -n true", 1, "");
    println!("silent {}", show(&sys, Options::default()).unwrap());
    let asks = Options {
        asks: Asks::InTerminal,
        ..Options::default()
    };
    println!("asked {}", sys.called("/usr/bin/sudo -v"));
    sys.set_output("/usr/bin/sudo -v", 1, "");
    println!("refused {}", show(&sys, asks).unwrap());
    println!("read {}", sys.called(DUMP));
    sys.set_output("/usr/bin/sudo -v", 0, "");
    println!("given {}", show(&sys, asks).unwrap());
}

#[test]
fn nothing_is_read_without_administrator_rights() {
    let out = printed!("rights_scenario");
    for line in [
        "silent 2",
        "asked false",
        "refused 1",
        "read false",
        "given 0",
        "heimr login-items",
    ] {
        assert!(out.contains(line), "{line}\n{out}");
    }
    assert!(out.contains("and none were given"), "{out}");
}
