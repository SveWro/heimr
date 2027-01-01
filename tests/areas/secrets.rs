use crate::support::{child, committed, dict, load, printed, quiet, row_status, s, setup_as, text};
use heimr::areas::files::sha256;
use heimr::commands::{ApplyOptions, CaptureOptions};
use heimr::ctx::Ctx;
use heimr::edit::FileOptions;
use heimr::fake::FakeSystem;
use heimr::journal;
use heimr::model::Status;
use heimr::plistutil;
use heimr::secrets::commands::refresh;
use heimr::secrets::compare::{differences, Difference};
use heimr::secrets::question::{while_text_is, Text};
use heimr::secrets::template::{Flaw, Kind, Reference, Template};
use heimr::secrets::{self, seen};
use heimr::state::State;
use heimr::system::{Output, System};
use heimr::{commands, edit};
use std::path::Path;

const LISTED: &str = "[machine.Air]\n\n[files]\nsecrets = [\".npmrc\"]\n";
const COPY: &str = "color=true\n//reg/:_authToken={{secret op://Private/npm/token}}\n";
const VALUE: &str = "npm-value-4711";
const FILLED: &str = "color=true\n//reg/:_authToken=npm-value-4711\n";
const OP: &str = "op read --no-newline op://Private/npm/token";
const REPO: &str = "/repo/files/home/.npmrc";
const MAC: &str = "/Users/test/.npmrc";
const STORE: &str = "/state.secrets";
const KEY: &str = "files/.npmrc";

fn mac_with(copy: &str, mac: Option<&str>) -> FakeSystem {
    let sys = setup_as("Air", LISTED);
    sys.add_file(Path::new(REPO), copy.as_bytes());
    if let Some(mac) = mac {
        sys.add_file_mode(Path::new(MAC), mac.as_bytes(), 0o600);
    }
    sys.set_output(OP, 0, VALUE);
    sys.set_answers(&["y"; 40]);
    sys
}

fn status(sys: &FakeSystem) -> Status {
    let (ctx, mut state) = load(sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    commands::plan(&ctx, &mut state, Some("files"), None, Default::default()).unwrap();
    row_status(&rows, KEY)
}

fn applied(sys: &FakeSystem) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = ApplyOptions::default().yes(true).all(true);
    commands::apply(&ctx, &mut state, Some("files"), None, options).unwrap()
}

fn captured(sys: &FakeSystem) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = CaptureOptions::default().yes(true).allow_text(true);
    commands::capture_to(&ctx, &mut state, Some("files"), Some("~/.npmrc"), options).unwrap()
}

fn add_of(sys: &FakeSystem, path: &str, options: FileOptions) -> anyhow::Result<i32> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    edit::files_add(&ctx, &mut state, path, options, None)
}

fn added(sys: &FakeSystem, given: &[&str], to: Option<&str>) -> anyhow::Result<i32> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let given: Vec<String> = given.iter().map(|g| g.to_string()).collect();
    let options = FileOptions::default().secrets(&given);
    let options = options.yes(true).allow_text(true);
    edit::files_add(&ctx, &mut state, "~/.npmrc", options, to)
}

fn refreshed(sys: &FakeSystem, files: &[&str]) -> anyhow::Result<i32> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let files: Vec<String> = files.iter().map(|f| f.to_string()).collect();
    refresh(&ctx, &mut state, &files)
}

fn read_a_secret(sys: &FakeSystem) -> bool {
    sys.called("op ") || sys.called("/usr/bin/security")
}

fn repo_text(sys: &FakeSystem) -> String {
    sys.file_text(Path::new(REPO)).unwrap()
}

fn mac_text(sys: &FakeSystem) -> String {
    sys.file_text(Path::new(MAC)).unwrap()
}

fn kept_text(sys: &FakeSystem) -> String {
    let held = |p: &str| sys.file_text(Path::new(p)).unwrap_or_default();
    format!("{}{}", held("/state.json"), held(STORE))
}

fn nothing_leaked(sys: &FakeSystem, value: &str) {
    for file in sys.list_files(Path::new("/repo")).unwrap() {
        let held = sys.file(&Path::new("/repo").join(&file)).unwrap();
        assert!(
            !String::from_utf8_lossy(&held).contains(value),
            "{} holds the value",
            file.display()
        );
    }
    let kept = kept_text(sys);
    assert!(!kept.contains(value), "{kept}");
    let mac = sys.file(Path::new(MAC)).unwrap_or_default();
    assert!(!kept.contains(&sha256(&mac)), "{kept}");
    assert!(!kept.contains(&sha256(value.as_bytes())), "{kept}");
    let calls = sys.calls().join("\n");
    assert!(!calls.contains(value), "{calls}");
}

#[test]
fn references_are_validated_strictly() {
    for good in [
        "op://Private/npm/token",
        "op://Private/npm registry/Section one/token",
        "op://abc-1_2.x/item/field",
        "keychain://service/account",
        "keychain://my%20service/me@example.com",
        "keychain://a%2Fb/c%25d",
    ] {
        assert_eq!(Reference::parse(good).unwrap().text(), good);
    }
    for bad in [
        "",
        "secret",
        "op://",
        "op://a/b",
        "op://a//c",
        "op://a/b/c/d/e",
        "op://a/b/c?attribute=otp",
        "op://a/b/$HOME",
        "op://a/b/c\n--help",
        "op://a/b/ c",
        "op://a/b/ü",
        "op://a/b/c;ls",
        "OP://a/b/c",
        "-op://a/b/c",
        "keychain://",
        "keychain://a",
        "keychain://a/",
        "keychain:///b",
        "keychain://a/b/c",
        "keychain://-w/b",
        "keychain://%2Dw/b",
        "keychain://a/%2d",
        "keychain://a/%00",
        "keychain://a/%0a",
        "keychain://a/%zz",
        "keychain://a/%+1",
        "keychain://a/%2",
        "keychain://a/%ff",
        "keychain://a b/c",
        "file:///etc/passwd",
        "sh://a/b/c",
    ] {
        assert!(Reference::parse(bad).is_err(), "{bad:?}");
    }
    assert!(Reference::parse(&format!("op://a/b/{}", "x".repeat(600))).is_err());
    let r = Reference::parse("keychain://a%2Fb/c%25d").unwrap();
    assert_eq!(r.kind, Kind::Keychain);
    assert_eq!(r.parts, ["a/b", "c%d"]);
}

fn flaw(text: &str) -> Flaw {
    match Template::of(text.as_bytes()) {
        Ok(_) => panic!("{text:?} was taken"),
        Err(flaw) => flaw,
    }
}

#[test]
fn a_damaged_placeholder_is_named_with_its_line() {
    for (bad, line) in [
        ("a\nb={{secret op://a/b/c\n", 2),
        ("{{secret op://a/b/c\n}}", 1),
        ("a\n\nx={{secret}}", 3),
        ("x={{secret\top://a/b/c}}", 1),
        ("x={{secret:op://a/b/c}}", 1),
        ("x={{secret  op://a/b/c}}", 1),
        ("x={{secret op://a/b/c }}", 1),
        ("x={{secret vault://a/b/c}}", 1),
        ("{{secret op://a/b/c}}{{secret op://a/b/d}}", 1),
    ] {
        assert_eq!(flaw(bad).line, Some(line), "{bad:?}");
    }
    let many = "x={{secret op://a/b/c}}\n".repeat(65);
    assert!(flaw(&many).why.contains("64"));
    assert!(flaw(&"x".repeat(1024 * 1024 + 1)).why.contains("1 MiB"));
    assert!(Template::of(b"\xff\xfe").is_err());
    assert!(!Template::parse("{{secrets}} {{secret_key}} {{ secret }}")
        .unwrap()
        .has_references());
}

#[test]
fn a_file_matches_only_when_the_text_around_the_references_is_the_same() {
    let t = Template::parse("a={{secret op://a/b/c}};b={{secret op://a/b/d}}!\nend\n").unwrap();
    for good in ["a=1;b=2!\nend\n", "a=;b=;b=x!!\nend\n", "a=ü;b=ü!\nend\n"] {
        assert!(t.matches(good.as_bytes()), "{good:?}");
    }
    for bad in [
        "a=;b=2!\nend\n",
        "a=1;b=!\nend\n",
        "a=1;b=2\nend\n",
        "a=1;b=2!\nend",
        "a=1;b=2!\nend\n\n",
        "a=1;b=2!\nEnd\n",
        "a=1\n;b=2!\nend\n",
        "a=1;b=2\r!\nend\n",
        "a=1;b=2!\r\nend\n",
        "",
        "a={{secret op://a/b/c}};b=2!\nend\n",
    ] {
        assert!(!t.matches(bad.as_bytes()), "{bad:?}");
    }
    assert!(!t.matches(b"a=\xff;b=2!\nend\n"));
    let last = Template::parse("x={{secret op://a/b/c}}").unwrap();
    assert!(last.matches(b"x=1"));
    assert!(!last.matches(b"x=1\n"));
    assert!(!last.matches(b"x=1\r"));
}

#[test]
fn matching_a_hostile_copy_stays_fast() {
    let copy = format!("{}b", "{{secret op://a/b/c}}aaaaaaaa".repeat(63));
    let t = Template::parse(&copy).unwrap();
    let mac = "a".repeat(1024 * 1024);
    let start = std::time::Instant::now();
    assert!(!t.matches(mac.as_bytes()));
    assert!(t.matches(format!("{mac}b").as_bytes()));
    let long = "x\n".repeat(200_000);
    assert!(matches!(
        differences(long.as_bytes(), "y\n".repeat(200_000).as_bytes()),
        Difference::Lines(_)
    ));
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
}

#[test]
fn a_matching_file_is_in_sync_and_nothing_reads_the_secret() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    assert_eq!(status(&sys), Status::InSync);
    let (ctx, mut state) = load(&sys);
    commands::status(&ctx, &mut state, None, None, Default::default()).unwrap();
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
    commands::check(&ctx, false).unwrap();
    assert!(!read_a_secret(&sys), "{:?}", sys.calls());
    nothing_leaked(&sys, VALUE);
    assert_eq!(sys.mode_of(Path::new(STORE)), Some(0o600));
}

#[test]
fn each_side_that_changed_shows_in_the_status() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    assert_eq!(status(&sys), Status::InSync);
    sys.add_file_mode(
        Path::new(MAC),
        FILLED.replace("4711", "9999").as_bytes(),
        0o600,
    );
    assert_eq!(status(&sys), Status::InSync, "a new value is no change");
    let longer = format!("{FILLED}save=1\n");
    sys.add_file_mode(Path::new(MAC), longer.as_bytes(), 0o600);
    assert_eq!(status(&sys), Status::Capture);
    nothing_leaked(&sys, VALUE);
    sys.add_file(Path::new(REPO), format!("{COPY}loglevel=warn\n").as_bytes());
    assert_eq!(status(&sys), Status::Conflict);
    sys.add_file_mode(
        Path::new(MAC),
        FILLED.replace("4711", "9999").as_bytes(),
        0o600,
    );
    assert_eq!(status(&sys), Status::Apply, "only the repository changed");
    assert!(!read_a_secret(&sys));
}

#[test]
fn another_reference_in_the_repository_is_something_to_apply() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    assert_eq!(status(&sys), Status::InSync);
    sys.add_file(Path::new(REPO), COPY.replace("/npm/", "/npm2/").as_bytes());
    assert_eq!(status(&sys), Status::Apply);
    sys.set_output("op read --no-newline op://Private/npm2/token", 0, "other-1");
    assert_eq!(applied(&sys), 0);
    assert_eq!(mac_text(&sys), FILLED.replace(VALUE, "other-1"));
    assert_eq!(status(&sys), Status::InSync);
}

#[test]
fn a_changed_file_leaves_no_hash_somebody_could_guess_from() {
    quiet();
    let sys = mac_with(COPY, Some("pin=1234\n"));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let row = rows.iter().find(|r| r.entry.key() == KEY).unwrap();
    let canon = row.entry.mac_canon();
    assert!(canon.starts_with("sha256:other-"), "{canon}");
    assert!(!canon.contains(&sha256(b"pin=1234\n")), "{canon}");
    assert_eq!(row.entry.mac.as_ref().unwrap().short(), "other text");
    let again = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(again[0].entry.mac_canon(), canon, "the value is stable");
    let other = mac_with(COPY, Some("pin=1234\n"));
    let (ctx, state) = load(&other);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_ne!(
        rows[0].entry.mac_canon(),
        canon,
        "every Mac has its own key"
    );
}

fn left_the_copy() -> FakeSystem {
    let sys = two_values();
    let mac = format!("{}save=1\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), mac.as_bytes());
    sys.add_file(Path::new(REPO), b"host={{secret op://v/i/b}}\n");
    sys
}

#[test]
fn a_store_others_can_read_is_closed_and_still_counts() {
    quiet();
    let sys = left_the_copy();
    let store = sys.file(Path::new(STORE)).unwrap();
    sys.add_file_mode(Path::new(STORE), &store, 0o644);
    refused(&sys, "op://v/i/a", "alpha-value-1111");
    assert_eq!(sys.mode_of(Path::new(STORE)), Some(0o600));
    assert_eq!(sys.file(Path::new(STORE)).unwrap(), store);

    let other = Path::new("/other.secrets");
    sys.add_file(Path::new("/other.json"), b"{}");
    sys.add_file_mode(other, &store, 0o640);
    sys.remove(Path::new(STORE)).unwrap();
    refused(&sys, "op://v/i/a", "alpha-value-1111");
    assert_eq!(sys.mode_of(other), Some(0o600));
}

#[test]
fn a_damaged_store_is_named_and_never_replaced() {
    quiet();
    let known = left_the_copy().file(Path::new(STORE)).unwrap();
    let cut = &known[..known.len() - 5];
    for damaged in [cut, b"{\"key\":\"short\"}", b"no json", b""] {
        for place in ["/state.secrets", "/other.secrets"] {
            let sys = left_the_copy();
            let store = Path::new(place);
            sys.add_file(Path::new("/other.json"), b"{}");
            sys.add_file_mode(store, damaged, 0o600);
            sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x\n");
            sys.add_file(Path::new("/Users/test/.zshrc"), b"x=alpha-value-1111\n");
            status(&sys);
            let way = format!("`mv {place} {place}.damaged && heimr ");
            refused(&sys, &way, "alpha-value-1111");
            let (mut ctx, _) = load(&sys);
            ctx.interactive = true;
            let notes = notes_of_capture(&ctx, None);
            assert_eq!(notes.matches(&way).count(), 2, "{notes}");
            assert!(commands::config_notes(&ctx).join("\n").contains(&way));
            assert!(secrets::holds(&ctx, ".zshrc"), "diff hides the lines");
            for plain in [false, true] {
                let why = add_of(&sys, "~/.zshrc", FileOptions::default().plain(plain));
                assert!(format!("{:#}", why.unwrap_err()).contains(&way));
            }
            assert_eq!(sys.file(store).unwrap(), damaged);
        }
        let sys = left_the_copy();
        sys.add_file_mode(Path::new(STORE), damaged, 0o600);
        assert_eq!(applied(&sys), 1, "heimr cannot note what it fills in");
        assert_eq!(sys.file(Path::new(STORE)).unwrap(), damaged);
        records_free_of(&sys, "alpha-value-1111");
        sys.add_file(Path::new(REPO), TWO.as_bytes());
        sys.add_file(
            Path::new(MAC),
            b"proxy=alpha-value-1111\nhost=bravo-value-2222\n",
        );
        let aside = Path::new("/state.secrets.damaged");
        sys.rename(Path::new(STORE), aside).unwrap();
        assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
        let (ctx, _) = load(&sys);
        assert!(secrets::trouble(&ctx).is_none());
        let marks = seen::Seen::open(&ctx).found(None, &["alpha-value-1111"], &[]);
        assert_eq!(marks, ["op://v/i/a"]);
    }
    let sys = left_the_copy();
    sys.add_file(Path::new("/foreign.secrets"), b"no file of heimr");
    let (ctx, _) = load(&sys);
    assert!(secrets::trouble(&ctx).is_none());
}

#[test]
fn the_keyed_hash_is_the_one_of_rfc_4231() {
    assert_eq!(
        seen::keyed(b"Jefe", b"what do ya want for nothing?"),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        seen::keyed(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First"
        ),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}

#[test]
fn apply_fills_in_the_value_for_this_user_alone() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    assert_eq!(mac_text(&sys), FILLED);
    assert_eq!(sys.mode_of(Path::new(MAC)), Some(0o600));
    assert_eq!(status(&sys), Status::InSync);
    nothing_leaked(&sys, VALUE);
}

#[test]
fn the_mode_of_a_file_with_references_is_never_open_to_others() {
    quiet();
    for (declared, want) in [
        ("644", 0o600),
        ("755", 0o700),
        ("400", 0o400),
        ("600", 0o600),
    ] {
        let sys = mac_with(COPY, None);
        let config = format!("{LISTED}mode = {{ \".npmrc\" = \"{declared}\" }}\n");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        assert_eq!(applied(&sys), 0);
        assert_eq!(sys.mode_of(Path::new(MAC)), Some(want), "{declared}");
        assert_eq!(status(&sys), Status::InSync, "{declared}");
        let (ctx, _) = load(&sys);
        let noted = commands::config_notes(&ctx)
            .iter()
            .any(|n| n.contains("only its owner can read it"));
        assert_eq!(noted, declared == "644" || declared == "755", "{declared}");
    }
}

#[test]
fn without_a_person_the_file_waits_and_the_others_are_written() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x\n");
    let (mut ctx, mut state) = load(&sys);
    for interactive in [false, true] {
        ctx.interactive = interactive;
        if interactive {
            sys.set_answers(&[]);
        }
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let sel: Vec<&commands::Row> = rows.iter().collect();
        let done = commands::apply_selected(&ctx, &mut state, &sel, false).unwrap();
        assert!(done.keys.contains("files/.zshrc"));
        assert!(!done.keys.contains(KEY));
        let notes = done.notes.join("\n");
        assert!(notes.contains("while a user is at this Mac"), "{notes}");
        assert!(notes.contains("heimr apply files ~/.npmrc"), "{notes}");
    }
    assert!(!read_a_secret(&sys));
    assert!(sys.file(Path::new(MAC)).is_none());
}

fn refusal(answer: Option<Output>) -> (FakeSystem, String) {
    let sys = mac_with(COPY, None);
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x\n");
    match answer {
        Some(o) => {
            let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
            sys.set_output_full(OP, o.code, &stdout, &o.stderr)
        }
        None => sys.without_tool("op"),
    }
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(done.keys.contains("files/.zshrc"));
    assert!(!done.keys.contains(KEY));
    assert!(sys.file(Path::new(MAC)).is_none());
    let notes = done.notes.join("\n");
    (sys, notes)
}

#[test]
fn a_value_that_cannot_be_read_leaves_only_its_file_out() {
    quiet();
    let out = |code, stdout: &str, stderr: &str| {
        Some(Output {
            code,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.into(),
        })
    };
    for (answer, expected) in [
        (None, "not installed"),
        (
            out(1, "", "[ERROR] you are not currently signed in. hush-hush"),
            "not signed in",
        ),
        (
            out(1, "", "[ERROR] \"npm\" isn't an item hush-hush"),
            "no single value",
        ),
        (out(7, "hush-hush", "hush-hush"), "code 7"),
        (out(0, "", ""), "empty"),
        (out(0, "  ", ""), "empty"),
        (out(0, "hush-hush\nmore", ""), "line break"),
        (out(0, "hush-hush\r", ""), "line break"),
        (out(0, "hush-hush\0", ""), "cannot write"),
        (out(0, "hush-hush{{secret x}}", ""), "cannot write"),
        (out(0, &"hush-hush".repeat(9000), ""), "64 KiB"),
    ] {
        let (_, notes) = refusal(answer);
        assert!(notes.contains("~/.npmrc: "), "{notes}");
        assert!(notes.contains(expected), "{expected}: {notes}");
        assert!(!notes.contains("hush"), "{notes}");
    }
}

#[test]
fn a_locked_vault_is_asked_only_once() {
    quiet();
    let sys = mac_with(COPY, None);
    let both = LISTED.replace("[\"", "[\".other\", \"");
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    let other = b"x={{secret op://Private/npm/other}}\n";
    sys.add_file(Path::new("/repo/files/home/.other"), other);
    let locked = "error: session expired, sign in to create one";
    sys.set_output_full(OP, 1, "", locked);
    sys.set_output_full("op read --no-newline op://Private/npm/other", 1, "", locked);
    applied(&sys);
    let asked = sys.calls().iter().filter(|c| c.starts_with("op ")).count();
    assert_eq!(asked, 1);
}

fn gone_item(vault: &str, item: &str) -> FakeSystem {
    let named = format!("op://{vault}/{item}/key");
    let sys = mac_with(&format!("a={{{{secret {named}}}}}\n"), None);
    let both = LISTED.replace("\".npmrc\"", "\".npmrc\", \".other\"");
    sys.add_file(Path::new("/repo/heimr.toml"), both.as_bytes());
    sys.add_file(Path::new("/repo/files/home/.other"), COPY.as_bytes());
    let said = format!(
        "[ERROR] could not read secret '{named}': could not receive item {vault}/{item}: \"{item}\" isn't an item in the \"{vault}\" vault. Specify the item with its UUID, name, or domain."
    );
    sys.set_output_full(&format!("op read --no-newline {named}"), 1, "", &said);
    committed(&sys, &["files/home/.npmrc"]);
    sys
}

#[test]
fn the_name_of_a_missing_item_says_nothing_about_the_sign_in() {
    quiet();
    for (vault, item) in [
        ("Private", "aws-session"),
        ("Private", "Signin Page"),
        ("Unlocked", "x"),
        ("Private", "authorizer"),
        ("session", "session"),
    ] {
        let sys = gone_item(vault, item);
        applied(&sys);
        let other = sys.file_text(Path::new("/Users/test/.other"));
        assert_eq!(other.as_deref(), Some(FILLED), "{vault} {item}");
        assert!(sys.file(Path::new(MAC)).is_none());
        sys.add_file(Path::new(MAC), format!("a={VALUE}\n").as_bytes());
        assert_eq!(added(&sys, &["op://Private/npm/token"], None).unwrap(), 0);
        assert_eq!(repo_text(&sys), format!("a={PLACE}\n"));
    }
    let sys = gone_item("Private", "aws-session");
    let named = "op read --no-newline op://Private/aws-session/key";
    let locked = "[ERROR] could not read aws-session: session expired, sign in again";
    sys.set_output_full(named, 1, "", locked);
    applied(&sys);
    assert!(sys.file(Path::new("/Users/test/.other")).is_none());
}

#[test]
fn a_symbolic_link_on_the_mac_is_not_followed() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.add_symlink(Path::new(MAC), b"elsewhere");
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(done.keys.is_empty());
    assert!(!read_a_secret(&sys));
}

#[test]
fn a_file_that_changes_while_the_vault_is_open_stays() {
    quiet();
    let sys = mac_with(COPY, Some("old\n"));
    sys.set_file_after(OP, Path::new(MAC), b"typed meanwhile\n");
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<&commands::Row> = rows.iter().collect();
    let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert!(done.keys.is_empty());
    assert!(done.notes.join(" ").contains("while heimr read"));
    assert_eq!(mac_text(&sys), "typed meanwhile\n");
}

const SECURITY: &str = "/usr/bin/security find-generic-password -s my service -a me";

fn from_keychain(shown: &str, details: &str) -> FakeSystem {
    let copy = "x={{secret keychain://my%20service/me}}\n";
    let sys = mac_with(copy, None);
    sys.set_output(&format!("{SECURITY} -w"), 0, format!("{shown}\n"));
    sys.set_output_full(&format!("{SECURITY} -g"), 0, "", details);
    applied(&sys);
    sys
}

#[test]
fn the_keychain_gives_its_value_without_the_line_end() {
    quiet();
    assert_eq!(
        mac_text(&from_keychain("plain value", "")),
        "x=plain value\n"
    );
    let hex = "password: 0x68C3BC6C7365  \"h\\303\\274lse\"\n";
    assert_eq!(mac_text(&from_keychain("68c3bc6c7365", hex)), "x=hülse\n");
    let looks = "password: \"68c3bc6c7365\"\n";
    assert_eq!(
        mac_text(&from_keychain("68c3bc6c7365", looks)),
        "x=68c3bc6c7365\n"
    );
    let sys = from_keychain("6162", "");
    assert_eq!(mac_text(&sys), "x=6162\n");
    assert!(
        !sys.called(&format!("{SECURITY} -g")),
        "printable hex is text"
    );
}

#[test]
fn the_keychain_says_what_is_missing() {
    quiet();
    for (code, expected) in [(44, "holds no password"), (36, "locked"), (9, "code 9")] {
        let sys = mac_with("x={{secret keychain://my%20service/me}}\n", None);
        sys.set_output_full(&format!("{SECURITY} -w"), code, "", "hush");
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = true;
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let sel: Vec<&commands::Row> = rows.iter().collect();
        let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
        let notes = done.notes.join(" ");
        assert!(
            notes.contains(expected) && !notes.contains("hush"),
            "{notes}"
        );
    }
}

#[test]
fn a_keychain_that_does_not_answer_may_still_show_its_window() {
    quiet();
    let window = "macOS may still show a window for it; deny it there and run the command again";
    for (copy, call, named) in [
        (
            "x={{secret keychain://my%20service/me}}\n",
            format!("{SECURITY} -w"),
            true,
        ),
        (COPY, OP.to_string(), false),
    ] {
        let sys = mac_with(copy, None);
        sys.set_output(&call, 0, "hush");
        sys.hang(&call);
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = true;
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let sel: Vec<&commands::Row> = rows.iter().collect();
        let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
        let notes = done.notes.join(" ");
        assert!(notes.contains("within 120 seconds"), "{notes}");
        assert_eq!(notes.contains(window), named, "{notes}");
    }
}

#[test]
fn after_a_new_password_capture_names_a_way_that_works() {
    quiet();
    let edited = |value: &str| format!("{}a=1\n", FILLED.replace(VALUE, value));
    for by_hand in [false, true] {
        let sys = mac_with(COPY, None);
        assert_eq!(applied(&sys), 0);
        sys.set_output(OP, 0, "npm-value-new");
        sys.add_file(Path::new(MAC), edited(VALUE).as_bytes());
        let (mut ctx, _) = load(&sys);
        ctx.interactive = true;
        let notes = while_text_is(&ctx, Text::Allowed, || notes_of_capture(&ctx, None));
        let way = "put the new value into the file, or make the same change in files/home/.npmrc and run `heimr files refresh ~/.npmrc`";
        assert!(notes.contains(way), "{notes}");
        assert!(!notes.contains("--secret"), "{notes}");
        if by_hand {
            sys.add_file(Path::new(REPO), format!("{COPY}a=1\n").as_bytes());
            assert_eq!(refreshed(&sys, &["~/.npmrc"]).unwrap(), 0);
        } else {
            sys.add_file(Path::new(MAC), edited("npm-value-new").as_bytes());
            assert_eq!(captured(&sys), 0);
        }
        assert_eq!(repo_text(&sys), format!("{COPY}a=1\n"));
        assert_eq!(mac_text(&sys), edited("npm-value-new"));
        assert_eq!(status(&sys), Status::InSync);
    }
}

#[test]
fn capture_puts_the_reference_back() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    let changed = format!("save=1\n{FILLED}again={VALUE}\n");
    sys.add_file_mode(Path::new(MAC), changed.as_bytes(), 0o600);
    assert_eq!(status(&sys), Status::Capture);
    assert_eq!(captured(&sys), 0);
    assert_eq!(
        repo_text(&sys),
        format!("save=1\n{COPY}again={{{{secret op://Private/npm/token}}}}\n")
    );
    assert_eq!(mac_text(&sys), changed);
    nothing_leaked(&sys, VALUE);
    assert_eq!(status(&sys), Status::InSync);
}

#[test]
fn another_edit_right_after_a_capture_is_no_conflict() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    status(&sys);
    sys.add_file(Path::new(MAC), format!("{FILLED}a=1\n").as_bytes());
    assert_eq!(captured(&sys), 0);
    sys.add_file(Path::new(MAC), format!("{FILLED}a=2\n").as_bytes());
    assert_eq!(status(&sys), Status::Capture);
}

#[test]
fn capture_refuses_what_it_cannot_put_back_safely() {
    quiet();
    let token = format!("{FILLED}//b/:_authToken=something-else\n");
    let github = format!("{FILLED}x=ghp_{}\n", "a".repeat(36));
    let inside = FILLED.replace(VALUE, "npm-value-47119");
    for (mac, value, expected) in [
        (format!("{FILLED}a=1\n"), "abc", "fewer than 8"),
        (
            format!("{FILLED}a=1\n"),
            "not-in-the-file",
            "is not in the file",
        ),
        (format!("{inside}a=1\n"), VALUE, "part of a longer word"),
        (token, VALUE, "npm login"),
        (github, VALUE, "GitHub token"),
        (
            format!("{FILLED}a={{{{secret op://a/b/c}}}}\n"),
            VALUE,
            "itself",
        ),
    ] {
        let sys = mac_with(COPY, Some(FILLED));
        status(&sys);
        sys.add_file_mode(Path::new(MAC), mac.as_bytes(), 0o600);
        sys.set_output(OP, 0, value);
        let (mut ctx, _) = load(&sys);
        ctx.interactive = true;
        let notes = notes_of_capture(&ctx, None);
        assert!(notes.contains(expected), "{expected}: {notes}");
        assert!(!notes.contains(value) || value == "abc", "{notes}");
        captured(&sys);
        assert_eq!(repo_text(&sys), COPY, "{expected}");
        nothing_leaked(&sys, VALUE);
    }
}

fn notes_of_capture(ctx: &Ctx, to: Option<&heimr::tomlutil::Layer>) -> String {
    let state = State::load(ctx.sys, &ctx.state_path).unwrap();
    let rows = commands::collect(ctx, &state, Some("files"), None).unwrap();
    let sel: Vec<_> = rows.iter().map(|r| &r.entry).collect();
    let mut doc = ctx.load_doc().unwrap();
    let area = crate::support::area("files");
    area.capture(ctx, &mut doc, &sel, to)
        .unwrap()
        .notes
        .join("\n")
}

#[test]
fn capture_needs_a_person_and_a_readable_vault() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    status(&sys);
    sys.add_file(Path::new(MAC), format!("{FILLED}a=1\n").as_bytes());
    let (mut ctx, _) = load(&sys);
    assert!(notes_of_capture(&ctx, None).contains("user at a terminal"));
    assert!(!read_a_secret(&sys));
    ctx.interactive = true;
    sys.without_tool("op");
    assert!(notes_of_capture(&ctx, None).contains("not installed"));
    assert_eq!(repo_text(&sys), COPY);
}

#[test]
fn capture_into_a_layer_that_does_not_list_the_file_is_refused() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    sys.add_file(
        Path::new("/repo/heimr.toml"),
        b"[machine.Air]\nfiles = { secrets = [\".npmrc\"] }\n\n[machine.Other]\n",
    );
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let to = heimr::tomlutil::Layer::Shared;
    let notes = notes_of_capture(&ctx, Some(&to));
    assert!(notes.contains("does not list the file"), "{notes}");
}

#[test]
fn values_that_are_the_same_or_contain_each_other_find_their_places() {
    quiet();
    let copy = "a={{secret op://v/i/a}}\nb={{secret op://v/i/b}}\nc={{secret op://v/i/c}}\n";
    let sys = mac_with(copy, None);
    sys.set_output("op read --no-newline op://v/i/a", 0, "same-value");
    sys.set_output("op read --no-newline op://v/i/b", 0, "same-value");
    sys.set_output("op read --no-newline op://v/i/c", 0, "same-value-longer");
    assert_eq!(applied(&sys), 0);
    let filled = mac_text(&sys);
    sys.add_file(Path::new(MAC), format!("{filled}d=1\n").as_bytes());
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{copy}d=1\n"));
    sys.add_file(Path::new(MAC), format!("{filled}d=same-value\n").as_bytes());
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let notes = notes_of_capture(&ctx, None);
    assert!(notes.contains("have the same value"), "{notes}");
}

#[test]
fn refresh_writes_the_new_value_and_leaves_changed_files_alone() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    sys.set_output(OP, 0, "npm-value-new");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    assert_eq!(mac_text(&sys), FILLED.replace(VALUE, "npm-value-new"));
    assert_eq!(status(&sys), Status::InSync);
    let writes = |sys: &FakeSystem| {
        let to = format!("write {MAC}");
        sys.calls().iter().filter(|c| **c == to).count()
    };
    let before = writes(&sys);
    assert_eq!(refreshed(&sys, &["~/.npmrc"]).unwrap(), 0);
    assert_eq!(writes(&sys), before, "a current file is not written again");
    let mine = format!("{FILLED}mine=1\n");
    sys.add_file(Path::new(MAC), mine.as_bytes());
    assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
    assert_eq!(mac_text(&sys), mine);
    assert!(refreshed(&sys, &["~/.zshrc"]).is_err());
    sys.set_answers(&[]);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 2);
}

#[test]
fn refresh_tightens_the_mode_and_fills_in_what_an_older_heimr_left() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.add_file_mode(Path::new(MAC), FILLED.as_bytes(), 0o644);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    assert_eq!(sys.mode_of(Path::new(MAC)), Some(0o600));
    sys.add_file_mode(Path::new(MAC), COPY.as_bytes(), 0o644);
    assert_ne!(status(&sys), Status::InSync);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    assert_eq!(mac_text(&sys), FILLED);
    assert_eq!(sys.mode_of(Path::new(MAC)), Some(0o600));
}

#[test]
fn files_add_with_a_reference_lists_the_file_and_asks_for_a_new_heimr() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    sys.remove(Path::new(REPO)).unwrap();
    let config = "[heimr]\nrequires = \"0.3.0\"\n\n[machine.Air]\n";
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert!(
        added(&sys, &[], None).is_err(),
        "the token is still refused"
    );
    assert_eq!(added(&sys, &["op://Private/npm/token"], None).unwrap(), 0);
    assert_eq!(repo_text(&sys), COPY);
    let now = text(&sys);
    assert!(now.contains("requires = \"0.4.0\""), "{now}");
    assert!(now.contains("secrets = [\".npmrc\"]"), "{now}");
    assert_eq!(status(&sys), Status::InSync);
    nothing_leaked(&sys, VALUE);
    let (ctx, _) = load(&sys);
    assert_eq!(commands::problems(&ctx).unwrap(), Vec::<String>::new());
    sys.add_file_mode(Path::new(MAC), format!("{FILLED}a=1\n").as_bytes(), 0o600);
    assert_eq!(added(&sys, &[], None).unwrap(), 0, "a second add keeps it");
    assert_eq!(repo_text(&sys), format!("{COPY}a=1\n"));
}

#[test]
fn files_add_keeps_a_newer_requires_and_leaves_nothing_after_a_refusal() {
    quiet();
    let config = "[heimr]\nrequires = \"0.5.0\"\n\n[machine.Air]\n";
    let sys = mac_with(COPY, Some(FILLED));
    sys.remove(Path::new(REPO)).unwrap();
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    for bad in ["--help", "vault://a/b/c", "op://a/b"] {
        assert!(added(&sys, &[bad], None).is_err(), "{bad}");
    }
    sys.set_output("op read --no-newline op://Private/npm/x", 0, "absent-value");
    assert!(added(&sys, &["op://Private/npm/x"], None).is_err());
    assert_eq!(text(&sys), config);
    assert!(sys.file(Path::new(REPO)).is_none());
    assert_eq!(added(&sys, &["op://Private/npm/token"], None).unwrap(), 0);
    assert!(text(&sys).contains("requires = \"0.5.0\""));
}

#[test]
fn files_remove_takes_the_file_off_the_list() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    let (ctx, mut state) = load(&sys);
    edit::files_remove(&ctx, &mut state, "~/.npmrc", None).unwrap();
    assert!(!text(&sys).contains("secrets"), "{}", text(&sys));
}

fn problems_with(config: &str, copy: &str) -> (String, String) {
    let sys = mac_with(copy, None);
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let (ctx, _) = load(&sys);
    (
        commands::problems(&ctx).unwrap().join("\n"),
        commands::config_notes(&ctx).join("\n"),
    )
}

#[test]
fn check_names_every_way_a_list_can_be_wrong() {
    let (problems, _) = problems_with(LISTED, "color=true\n");
    assert!(problems.contains("holds no reference"), "{problems}");
    let (problems, _) = problems_with(LISTED, "x={{secret vault://a/b/c}}\n");
    assert!(
        problems.contains(".npmrc:1:") && problems.contains("\"vault\""),
        "{problems}"
    );
    let (problems, notes) = problems_with("[machine.Air]\n", "x={{secret op://a/b/c}}\n");
    assert_eq!(problems, "");
    assert!(notes.contains("does not list .npmrc"), "{notes}");
    let more = LISTED.replace("[\"", "[\".missing\", \"");
    let (problems, _) = problems_with(&more, COPY);
    assert!(
        problems.contains("lists .missing") && !problems.contains("lists .npmrc"),
        "{problems}"
    );
    let outside = LISTED.replace("[\"", "[\"../x\", \"");
    let (problems, _) = problems_with(&outside, COPY);
    assert!(problems.contains("not a path inside"), "{problems}");
    let off = format!("{LISTED}\n[machine.Air.files]\nsecrets = [\"-.npmrc\"]\n");
    let (_, notes) = problems_with(&off.replacen("[machine.Air]\n", "", 1), COPY);
    assert!(notes.contains("does not list .npmrc"), "{notes}");
    let (problems, notes) = problems_with(LISTED, COPY);
    assert_eq!((problems.as_str(), notes.as_str()), ("", ""));
}

#[test]
fn check_still_finds_a_secret_beside_the_references() {
    let token = format!("{COPY}//b/:_authToken=in-the-clear\n");
    assert!(problems_with(LISTED, &token).0.contains("npm login"));
    let key = format!("{COPY}-----BEGIN RSA PRIVATE KEY-----\n");
    assert!(problems_with(LISTED, &key).0.contains("private key"));
    let part = COPY.replace("}}", "}}rest");
    assert!(problems_with(LISTED, &part).0.contains("npm login"));
}

#[test]
fn login_files_pass_only_when_every_password_is_a_reference() {
    let r = "{{secret op://a/b/c}}";
    for (rel, good, bad) in [
        (
            ".netrc",
            "machine h login me password R\n",
            "machine h password R machine i password x\n",
        ),
        (".pgpass", "# c\nh:1:d:u:R\n", "h:1:d:u:R\nh:1:d:u:x\n"),
        (
            ".git-credentials",
            "https://me:R@h\nhttps://R@h\n",
            "https://me:R@h\nhttps://me:x@h\n",
        ),
        (
            ".aws/credentials",
            "[a]\naws_secret_access_key = R\n",
            "[a]\nAWS_Secret_Access_Key = x\naws_session_token = R\n",
        ),
        (
            ".config/gh/hosts.yml",
            "github.com:\n  oauth_token: R\n",
            "github.com:\n  oauth_token: x\n  user: R\n",
        ),
        (
            ".docker/config.json",
            "{\"auths\":{\"h\":{\"auth\":\"R\"}}}",
            "{\"h\":{\"auth\":\"R\"},\"i\":{\"auth\": \"x\"}}",
        ),
        (".pypirc", "password = R\n", "password: x\nusername = R\n"),
    ] {
        let found = |copy: &str| {
            let template = Template::parse(&copy.replace('R', r)).unwrap();
            secrets::leftover::exposed(rel, &template)
        };
        assert_eq!(found(good), None, "{rel}");
        assert!(found(bad).is_some(), "{rel}");
    }
}

#[test]
fn a_damaged_copy_is_not_compared_and_not_written() {
    quiet();
    let sys = mac_with("x={{secret op://a/b}}\n", Some("x=1\n"));
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(row_status(&rows, KEY), Status::Unreadable);
    let sel: Vec<&commands::Row> = rows.iter().collect();
    commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
    assert_eq!(mac_text(&sys), "x=1\n");
}

#[test]
fn holds_tells_which_files_have_values_in_them() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    sys.add_file(Path::new("/repo/files/home/.zshrc"), b"x\n");
    status(&sys);
    let (ctx, _) = load(&sys);
    assert!(secrets::holds(&ctx, ".npmrc"));
    assert!(!secrets::holds(&ctx, ".zshrc"));
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    sys.add_file(Path::new(REPO), b"color=true\n");
    let (mut ctx, state) = load(&sys);
    assert!(secrets::holds(&ctx, ".npmrc"), "the values are still there");
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(row_status(&rows, KEY), Status::Apply);
    let row = rows.iter().find(|r| r.entry.key() == KEY).unwrap();
    assert_eq!(
        row.entry.mac_canon(),
        format!("sha256:{}", sha256(COPY.as_bytes()))
    );
    ctx.interactive = true;
    assert!(notes_of_capture(&ctx, None).contains("filled in for references"));
    let refused = format!("{:#}", added(&sys, &[], Some("here")).unwrap_err());
    assert!(refused.contains("filled in for references"), "{refused}");
    assert_eq!(applied(&sys), 0);
    let (ctx, _) = load(&sys);
    assert!(!secrets::holds(&ctx, ".npmrc"));
}

#[test]
fn shown_scenario() {
    if !child() {
        return;
    }
    let flags = heimr::ui::Flags {
        verbose: true,
        ..Default::default()
    };
    heimr::ui::init(heimr::ui::Choice::Never, flags);
    let sys = mac_with(COPY, None);
    let (ctx, mut state) = load(&sys);
    commands::plan(&ctx, &mut state, Some("files"), None, Default::default()).unwrap();
    applied(&sys);
    let mac = format!("color=false\n{FILLED}extra=hush-hush\n");
    sys.add_file(Path::new(MAC), mac.as_bytes());
    let (ctx, mut state) = load(&sys);
    commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
    commands::plan(&ctx, &mut state, Some("files"), None, Default::default()).unwrap();
    commands::status(&ctx, &mut state, None, None, Default::default()).unwrap();
    edit::files_list(&ctx).unwrap();
    captured(&sys);
    sys.set_output(OP, 0, "hush-again");
    refreshed(&sys, &[]).unwrap();
}

#[test]
fn nothing_on_the_screen_shows_a_value() {
    let out = printed!("shown_scenario");
    assert!(out.contains("with op://Private/npm/token"), "{out}");
    assert!(out.contains("1 line on this Mac"), "{out}");
    assert!(out.contains("1 reference"), "{out}");
    assert!(!out.contains(VALUE) && !out.contains("hush"), "{out}");
    assert!(!out.contains("color=false"), "{out}");
}

#[test]
fn a_diff_shows_only_lines_the_repository_has() {
    let shown = |copy: &str, mac: &str| match differences(copy.as_bytes(), mac.as_bytes()) {
        Difference::Lines(lines) => lines,
        other => panic!("{other:?}"),
    };
    let copy = "a\nb\nt={{secret op://a/b/c}}\nc\n";
    let out = shown(copy, "b\nt=hush\nx=hush\nc\nc\n").join("\n");
    assert!(!out.contains("hush"), "{out}");
    assert!(out.contains("-a") && out.contains("+c"), "{out}");
    assert!(out.contains(" t={{secret op://a/b/c}}"), "{out}");
    let damaged = shown("a\nt={{secret nope}}\n", "a\nt=hush\n").join("\n");
    assert!(!damaged.contains("hush"), "{damaged}");
    assert_eq!(
        differences(copy.as_bytes(), b"a\nb\nt=1\nc\n"),
        Difference::Same
    );
    assert_eq!(
        differences(b"a", &vec![b'x'; 1024 * 1024 + 1]),
        Difference::TooLarge
    );
}

#[test]
fn a_list_in_another_spelling_still_counts() {
    quiet();
    let config = "[files]\nsecrets = [\".NPMRC\"]\n\n[machine.Air]\n\n[machine.Mini]\n";
    let (problems, notes) = problems_with(config, COPY);
    assert_eq!((problems.as_str(), notes.as_str()), ("", ""));
    let sys = mac_with(COPY, None);
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert_eq!(applied(&sys), 0);
    assert_eq!(mac_text(&sys), FILLED);
}

#[test]
fn without_a_place_for_the_key_there_is_no_hash_at_all() {
    quiet();
    let sys = mac_with(COPY, Some("pin=1234\n"));
    sys.add_symlink(Path::new(STORE), b"");
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    assert_eq!(rows[0].entry.mac_canon(), "sha256:other-unknown");
}

#[test]
fn a_file_only_some_macs_list_is_named_for_the_others() {
    quiet();
    let config = "[machine.Air.files]\nsecrets = [\".npmrc\"]\n\n[machine.Mini]\n";
    let (problems, notes) = problems_with(config, COPY);
    assert_eq!(problems, "");
    assert!(notes.contains("does not list .npmrc for Mini"), "{notes}");
}

fn recorded(value: &str, before: Option<&str>) -> Vec<journal::Change> {
    let sys = mac_with(COPY, before);
    sys.set_output(OP, 0, value);
    assert_eq!(applied(&sys), 0);
    assert_eq!(mac_text(&sys), FILLED.replace(VALUE, value));
    let record = sys.file_text(Path::new("/state.undo/00000001.json"));
    let run: journal::Run = serde_json::from_str(&record.unwrap()).unwrap();
    run.changes
}

#[test]
fn damaged_notes_keep_a_text_that_could_hold_a_value_out_of_the_record() {
    quiet();
    for (before, kept) in [("alpha-value-1111", false), ("dark", true)] {
        let sys = left_the_copy();
        let config = "[machine.Air]\n\n[defaults.\"a.b\"]\nx = \"new\"\n";
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        let mac = dict(&[("x", s(before))]);
        sys.set_plist("defaults export a.b -", &mac);
        sys.add_file_mode(Path::new(STORE), b"no json", 0o600);
        let (ctx, mut state) = load(&sys);
        let options = ApplyOptions::default().yes(true).all(true);
        commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
        let last = sys.list_files(Path::new("/state.undo")).unwrap();
        let last = Path::new("/state.undo").join(last.last().unwrap());
        let run: journal::Run = serde_json::from_slice(&sys.file(&last).unwrap()).unwrap();
        assert_eq!(run.changes[0].key, "defaults/a.b/x");
        let value = run.changes[0].before.value();
        assert_eq!(value.is_some(), kept, "{before}: {:?}", run.changes);
    }
}

#[test]
fn the_record_for_undo_tells_nothing_about_the_value() {
    let old = Some("old=npm-value-0815\n");
    let changes = recorded(VALUE, old);
    assert_eq!(changes, recorded("another-value-12", old));
    assert_eq!(changes, recorded(VALUE, Some("old=another-value-34\n")));
    assert_eq!(changes.len(), 1);
    assert!(matches!(changes[0].before, journal::Before::Withheld(_)));
    let made = recorded(VALUE, None).remove(0);
    assert_eq!(made.before, journal::Before::Absent);
    let after = made.after.unwrap();
    assert!(after.starts_with("sealed "), "{after}");
    assert!(!after.contains(&sha256(FILLED.as_bytes())), "{after}");
    assert_ne!(Some(after), recorded(VALUE, None).remove(0).after);
}

#[test]
fn undo_leaves_a_file_with_references_alone() {
    let sys = mac_with(COPY, Some("old=npm-value-0815\n"));
    assert_eq!(applied(&sys), 0);
    let (ctx, mut state) = load(&sys);
    let options = commands::UndoOptions::default().yes(true);
    assert_eq!(
        commands::undo(&ctx, &mut state, None, None, options).unwrap(),
        1
    );
    assert_eq!(mac_text(&sys), FILLED);
}

fn undone(sys: &FakeSystem) -> i32 {
    let (ctx, mut state) = load(sys);
    let options = commands::UndoOptions::default().yes(true);
    commands::undo(&ctx, &mut state, None, None, options).unwrap()
}

#[test]
fn undo_removes_a_file_with_references_that_was_not_there_before() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    let (ctx, _) = load(&sys);
    assert!(secrets::holds_values(&ctx, ".npmrc"));
    assert_eq!(undone(&sys), 0);
    assert!(!sys.called("/usr/bin/trash"), "{:?}", sys.calls());
    assert!(sys.file(Path::new(MAC)).is_none());
    let (ctx, _) = load(&sys);
    assert!(!secrets::holds_values(&ctx, ".npmrc"));

    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    let mine = FILLED.replace("4711", "typed");
    sys.add_file(Path::new(MAC), mine.as_bytes());
    status(&sys);
    assert_eq!(undone(&sys), 1);
    assert_eq!(mac_text(&sys), mine, "a value typed by hand remains");
}

#[test]
fn undo_keeps_a_file_with_references_whose_copy_has_changed_since() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    let copy = COPY.replace("color=true", "color=false");
    sys.add_file(Path::new(REPO), copy.as_bytes());
    assert_eq!(undone(&sys), 0);
    assert!(sys.called(&format!("/usr/bin/trash -s {MAC}")));
    assert!(sys.file(Path::new(MAC)).is_none());
}

#[test]
fn undo_says_that_the_trash_keeps_the_values_of_a_file_with_references() {
    if child() {
        let sys = mac_with(COPY, None);
        applied(&sys);
        sys.add_file(Path::new(REPO), COPY.replace("true", "false").as_bytes());
        undone(&sys);
        return;
    }
    let out = printed!("undo_says_that_the_trash_keeps_the_values_of_a_file_with_references");
    assert!(out.contains(secrets::IN_THE_TRASH), "{out}");
}

#[test]
fn a_run_that_was_cut_off_after_the_write_can_be_undone() {
    quiet();
    for by_hand in [false, true] {
        let sys = mac_with(COPY, None);
        assert_eq!(applied(&sys), 0);
        let at = Path::new("/state.undo/00000001.json");
        let mut run: journal::Run = serde_json::from_slice(&sys.file(at).unwrap()).unwrap();
        run.ended = false;
        run.changes[0].after = None;
        sys.add_file(at, &serde_json::to_vec(&run).unwrap());
        if by_hand {
            let mine = FILLED.replace("4711", "typed");
            sys.add_file(Path::new(MAC), mine.as_bytes());
            status(&sys);
        }
        assert_eq!(undone(&sys), i32::from(by_hand));
        assert_eq!(sys.file(Path::new(MAC)).is_some(), by_hand);
    }
}

fn records_free_of(sys: &FakeSystem, value: &str) {
    for file in sys.list_files(Path::new("/state.undo")).unwrap() {
        let bytes = sys.file(&Path::new("/state.undo").join(&file)).unwrap();
        let run: journal::Run = serde_json::from_slice(&bytes).unwrap();
        for change in &run.changes {
            let before = change.before.value().flatten();
            let data = before.as_ref().and_then(journal::file_parts);
            let text = String::from_utf8_lossy(data.map_or(b"", |(data, _)| data)).into_owned();
            assert!(!text.contains(value), "{text}");
        }
    }
}

fn refused(sys: &FakeSystem, expected: &str, value: &str) {
    let before = repo_text(sys);
    let (mut ctx, _) = load(sys);
    ctx.interactive = true;
    let notes = notes_of_capture(&ctx, None);
    assert!(notes.contains(expected), "{expected}: {notes}");
    assert!(!notes.contains(value), "{notes}");
    captured(sys);
    assert_eq!(repo_text(sys), before);
    nothing_leaked(sys, value);
}

const TWO: &str = "proxy={{secret op://v/i/a}}\nhost={{secret op://v/i/b}}\n";
const READ_A: &str = "op read --no-newline op://v/i/a";
const READ_B: &str = "op read --no-newline op://v/i/b";

fn two_values() -> FakeSystem {
    let sys = mac_with(TWO, None);
    sys.set_output(READ_A, 0, "alpha-value-1111");
    sys.set_output(READ_B, 0, "bravo-value-2222");
    assert_eq!(applied(&sys), 0);
    sys
}

#[test]
fn capture_never_stores_a_value_whose_reference_left_the_copy() {
    quiet();
    let left = "host={{secret op://v/i/b}}\n";
    for (added, repo) in [
        ("save=1\n", left.to_string()),
        ("", left.to_string()),
        ("save=1\n", format!("{left}other=1\n")),
    ] {
        let sys = two_values();
        let mac = format!("{}{added}", mac_text(&sys));
        sys.add_file(Path::new(MAC), mac.as_bytes());
        sys.add_file(Path::new(REPO), repo.as_bytes());
        refused(&sys, "op://v/i/a", "alpha-value-1111");
        sys.set_output(READ_A, 0, "alpha-value-new");
        refused(&sys, "op://v/i/a", "alpha-value-1111");
        assert_eq!(applied(&sys), 0);
        sys.add_file(
            Path::new(MAC),
            format!("{}x=1\n", mac_text(&sys)).as_bytes(),
        );
        assert_eq!(captured(&sys), 0);
        assert_eq!(repo_text(&sys), format!("{repo}x=1\n"));
    }
}

#[test]
fn capture_finds_a_value_typed_by_hand_where_the_reference_is_gone() {
    quiet();
    let sys = two_values();
    sys.set_output(READ_A, 0, "alpha-value-new");
    let mac = mac_text(&sys).replace("alpha-value-1111", "alpha-value-new");
    sys.add_file(Path::new(MAC), format!("{mac}x=1\n").as_bytes());
    sys.add_file(Path::new(REPO), b"host={{secret op://v/i/b}}\n");
    refused(&sys, "op://v/i/a", "alpha-value-new");
    sys.set_output(READ_A, 7, "");
    refused(&sys, "cannot determine", "alpha-value-new");
}

#[test]
fn a_reference_removed_on_both_sides_is_no_longer_asked_for() {
    quiet();
    let sys = two_values();
    let host = "host={{secret op://v/i/b}}\n";
    sys.add_file(Path::new(REPO), host.as_bytes());
    sys.add_file(Path::new(MAC), b"host=bravo-value-2222\n");
    assert_eq!(status(&sys), Status::InSync);
    sys.add_file(Path::new(MAC), b"host=bravo-value-2222\nx=1\n");
    sys.set_output(READ_A, 7, "");
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{host}x=1\n"));
}

#[test]
fn another_name_for_the_same_value_is_no_leftover() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    let copy = COPY.replace("/npm/", "/npm2/");
    sys.add_file(Path::new(REPO), copy.as_bytes());
    sys.set_output("op read --no-newline op://Private/npm2/token", 0, VALUE);
    sys.add_file(Path::new(MAC), format!("{FILLED}a=1\n").as_bytes());
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{copy}a=1\n"));
}

const KEYED: &str = "color=true\nkey={{secret op://Private/npm/token}}\n";

fn off_the_list(copy: &str) -> FakeSystem {
    let sys = mac_with(KEYED, None);
    assert_eq!(applied(&sys), 0);
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    sys.add_file(Path::new(REPO), copy.as_bytes());
    let mac = format!("{}save=1\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), mac.as_bytes());
    sys
}

fn off_the_list_scenario() {
    for copy in [KEYED, "color=true\n"] {
        let sys = off_the_list(copy);
        let (ctx, mut state) = load(&sys);
        commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
        captured(&sys);
        added(&sys, &[], None).unwrap_err();
    }
}

#[test]
fn shown_off_the_list_scenario() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        off_the_list_scenario();
    }
}

#[test]
fn a_file_taken_off_the_list_and_edited_stays_private() {
    let out = printed!("shown_off_the_list_scenario");
    assert!(out.contains("2 lines on this Mac"), "{out}");
    assert!(out.contains("--plain"), "{out}");
    assert!(!out.contains(VALUE), "{out}");
    quiet();
    for copy in [KEYED, "color=true\n"] {
        let sys = off_the_list(copy);
        refused(&sys, "filled in for references", VALUE);
        status(&sys);
        nothing_leaked(&sys, VALUE);
        assert_eq!(applied(&sys), 0);
        assert_eq!(mac_text(&sys), copy);
        records_free_of(&sys, VALUE);
        let (ctx, _) = load(&sys);
        assert!(!secrets::holds(&ctx, ".npmrc"), "heimr wrote a plain copy");
    }
}

#[test]
fn a_copy_with_references_alone_keeps_the_file_private() {
    quiet();
    let sys = off_the_list(KEYED);
    sys.remove(Path::new(STORE)).unwrap();
    refused(&sys, "filled in for references", VALUE);
    let text = format!("{KEYED}more=1\n");
    sys.add_file(Path::new(MAC), text.as_bytes());
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), text, "a file about references is ordinary");
}

#[test]
fn another_name_or_another_project_does_not_uncover_a_file() {
    quiet();
    let sys = off_the_list("color=true\n");
    let machine = "[machine.Mini]\n";
    sys.add_file(Path::new("/repo/heimr.toml"), machine.as_bytes());
    let mini = |state: &str| {
        let state = Some(state.into());
        Ctx::load(&sys, Some("/repo".into()), Some("Mini".into()), state).unwrap()
    };
    assert!(secrets::holds(&mini("/state.json"), ".npmrc"));
    assert!(secrets::holds(&mini("/other.json"), ".npmrc"));
    assert!(secrets::holds(&mini("/state.json"), ".NPMRC"));
    sys.add_file(Path::new(MAC), b"color=false\n");
    assert!(!secrets::holds(&mini("/other.json"), ".npmrc"));
}

fn added_plain(sys: &FakeSystem) -> anyhow::Result<i32> {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = FileOptions::default().plain(true);
    edit::files_add(&ctx, &mut state, "~/.npmrc", options, None)
}

#[test]
fn plain_stores_the_file_once_no_value_is_left_in_it() {
    quiet();
    let sys = off_the_list("color=true\n");
    let why = format!("{:#}", added_plain(&sys).unwrap_err());
    assert!(
        why.contains("still has a value of op://Private/npm/token"),
        "{why}"
    );
    committed(&sys, &["files/home/.npmrc"]);
    sys.set_output(OP, 0, "typed-by-hand");
    sys.add_file(Path::new(MAC), b"key=typed-by-hand\n");
    assert!(added_plain(&sys).is_err());
    nothing_leaked(&sys, VALUE);
    nothing_leaked(&sys, "typed-by-hand");
    sys.add_file(Path::new(MAC), b"color=false\n");
    assert!(added(&sys, &[], None).is_err(), "only on request");
    assert_eq!(added_plain(&sys).unwrap(), 0);
    assert_eq!(repo_text(&sys), "color=false\n");
    sys.add_file(Path::new(MAC), b"color=blue\n");
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), "color=blue\n");
    let listed = mac_with(COPY, Some(FILLED));
    let why = format!("{:#}", added_plain(&listed).unwrap_err());
    assert!(why.contains("lists .npmrc"), "{why}");
}

#[test]
fn an_old_value_beside_a_new_one_is_refused() {
    quiet();
    let line = "proxy=http://me:{{secret op://v/i/a}}@p\n";
    let sys = mac_with(&format!("{line}https-{line}"), None);
    sys.set_output(READ_A, 0, "alpha-value-1111");
    assert_eq!(applied(&sys), 0);
    let new = mac_text(&sys).replacen("1111", "NEW9", 1);
    sys.set_output(READ_A, 0, "alpha-value-NEW9");
    sys.add_file(Path::new(MAC), format!("{new}x=1\n").as_bytes());
    refused(&sys, "only 1 time", "alpha-value-1111");
    let more = format!("{new}x=alpha-value-NEW9\n");
    sys.add_file(Path::new(MAC), more.as_bytes());
    refused(&sys, "still has a value of op://v/i/a", "alpha-value-1111");
}

#[test]
fn a_new_value_that_contains_the_old_one_can_be_captured() {
    quiet();
    let sys = mac_with(COPY, None);
    assert_eq!(applied(&sys), 0);
    for (value, rest) in [("npm-value-4711!", ""), ("npm-value-4711!x", "a=1\n")] {
        sys.set_output(OP, 0, value);
        let mac = format!("{}{rest}", FILLED.replace(VALUE, value));
        sys.add_file(Path::new(MAC), mac.as_bytes());
        assert_eq!(captured(&sys), 0, "{value}");
        assert_eq!(repo_text(&sys), format!("{COPY}{rest}"));
        assert_eq!(status(&sys), Status::InSync, "{value}");
    }
}

#[test]
fn text_of_the_copy_that_equals_the_value_stays_text() {
    quiet();
    let copy = "user=postgres\npassword={{secret op://v/i/a}}\n";
    let sys = mac_with(copy, None);
    sys.set_output(READ_A, 0, "postgres");
    assert_eq!(applied(&sys), 0);
    sys.add_file(
        Path::new(MAC),
        format!("{}x=1\n", mac_text(&sys)).as_bytes(),
    );
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{copy}x=1\n"));
    let more = format!("{}db=postgres\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), more.as_bytes());
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let notes = while_text_is(&ctx, Text::Allowed, || notes_of_capture(&ctx, None));
    assert!(notes.contains("1 more place"), "{notes}");
}

#[test]
fn files_add_lists_the_file_in_the_layer_that_gets_the_copy() {
    quiet();
    let own = "/repo/files/machines/Air/.npmrc";
    for shared in ["", "\n[files]\nsecrets = [\"-.npmrc\"]\n"] {
        let sys = mac_with(COPY, Some(FILLED));
        sys.remove(Path::new(REPO)).unwrap();
        sys.add_file(Path::new(own), COPY.as_bytes());
        let config =
            format!("[machine.Air.files]\nsecrets = [\".npmrc\"]\n\n[machine.Mini]\n{shared}");
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        assert_eq!(added(&sys, &[], Some("shared")).unwrap(), 0);
        assert_eq!(repo_text(&sys), COPY);
        let mini = Ctx::load(&sys, Some("/repo".into()), Some("Mini".into()), None).unwrap();
        assert!(secrets::listed(&mini, ".npmrc"), "{}", text(&sys));
        let (ctx, _) = load(&sys);
        let notes = commands::config_notes(&ctx).join("\n");
        assert!(!notes.contains("does not list"), "{notes}");
    }
}

#[test]
fn a_file_inside_the_repository_gets_no_value() {
    quiet();
    for (rel, listed) in [
        ("repo/files/home/x", None),
        (
            "other/x",
            Some(r#"{"projects":{"other":"/Users/test/other"}}"#),
        ),
    ] {
        let config = LISTED.replace(".npmrc", rel);
        let home = Path::new("/Users/test/repo");
        let sys = mac_with(COPY, None);
        sys.set_answers(&["y"; 40]);
        sys.add_file(&home.join("heimr.toml"), config.as_bytes());
        sys.add_file(&home.join("files/home").join(rel), COPY.as_bytes());
        if let Some(list) = listed {
            let at = heimr::projects::list_path(Path::new("/Users/test"));
            sys.add_file(&at, list.as_bytes());
        }
        let state = Some("/state.json".into());
        let mut ctx = Ctx::load(&sys, Some(home.into()), None, state).unwrap();
        ctx.interactive = true;
        let mut state = State::load(&sys, &ctx.state_path).unwrap();
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let sel: Vec<&commands::Row> = rows.iter().collect();
        let done = commands::apply_selected(&ctx, &mut state, &sel, true).unwrap();
        let notes = done.notes.join("\n");
        assert!(
            done.keys.is_empty() && notes.contains("lies inside the repository"),
            "{notes}"
        );
        assert!(!read_a_secret(&sys));
        assert!(sys.file(&Path::new("/Users/test").join(rel)).is_none());
        let problems = commands::problems(&ctx).unwrap().join("\n");
        assert!(
            problems.contains("lies inside the repository"),
            "{problems}"
        );
    }
}

#[test]
fn an_edit_next_to_a_value_is_an_edit() {
    quiet();
    let copy = "export TOKEN={{secret op://v/i/a}}\n";
    let edited = "export TOKEN=alpha-value-1111; export EDITOR=vim\n";
    let sys = mac_with(copy, None);
    sys.set_output(READ_A, 0, "alpha-value-1111");
    assert_eq!(applied(&sys), 0);
    sys.add_file(Path::new(MAC), edited.as_bytes());
    assert_eq!(status(&sys), Status::Capture);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
    assert_eq!(mac_text(&sys), edited);
    assert_eq!(captured(&sys), 0);
    let stored = copy.replace("}}", "}}; export EDITOR=vim");
    assert_eq!(repo_text(&sys), stored);
    assert_eq!(status(&sys), Status::InSync);

    let sys = mac_with(copy, Some(edited));
    sys.set_output(READ_A, 0, "alpha-value-1111");
    assert_eq!(status(&sys), Status::InSync, "heimr knows no value yet");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
    assert_eq!(mac_text(&sys), edited);
}

#[test]
fn a_second_question_of_the_keychain_that_is_declined_writes_nothing() {
    quiet();
    let sys = mac_with("x={{secret keychain://my%20service/me}}\n", None);
    sys.set_output(&format!("{SECURITY} -w"), 0, "70c3a4737377c3b67274\n");
    sys.set_output_full(&format!("{SECURITY} -g"), 128, "", "User canceled");
    assert_eq!(applied(&sys), 1);
    assert!(sys.file(Path::new(MAC)).is_none());
}

#[test]
fn a_password_in_a_comment_or_on_the_next_line_is_found() {
    let r = "{{secret op://a/b/c}}";
    for (rel, copy, shown) in [
        (".pgpass", "#h:5432:main:me:old-pass\nh:1:d:u:R\n", true),
        (
            ".pgpass",
            "# host:port:db:user:password\nh:1:d:u:R\n",
            false,
        ),
        (".pgpass", "# h:5432:main:me:R\nh:1:d:u:R\n", false),
        (
            ".git-credentials",
            "#https://me:x@h\nhttps://me:R@h\n",
            true,
        ),
        (".git-credentials", "# mine\nhttps://me:R@h\n", false),
        (
            ".docker/config.json",
            "{\"h\":{\"auth\":\n\"x\"},\"i\":\"R\"}",
            true,
        ),
        (".docker/config.json", "{\"h\":{\"auth\":\n\"R\"}}", false),
        (
            ".docker/config.json",
            "{\"h\":{\"auth\":\n  \"x\"},\"i\":\"R\",}",
            true,
        ),
        (
            ".docker/config.json",
            "{\"h\":{\"auth\":\"\"},\"i\":\"R\"}",
            false,
        ),
        (".pypirc", "[a]\npassword =\n  x\nb = R\n", true),
        (".pypirc", "[a]\npassword =\n  R\n", false),
        (".pypirc", "[a]\npassword =\nb = R\n", false),
        (
            ".config/gh/hosts.yml",
            "h:\n  oauth_token: >-\n    x\n  u: R\n",
            true,
        ),
    ] {
        let template = Template::parse(&copy.replace('R', r)).unwrap();
        let found = secrets::leftover::exposed(rel, &template);
        assert_eq!(found.is_some(), shown, "{rel} {copy:?}: {found:?}");
    }
}

#[test]
fn a_note_about_the_earlier_file_comes_only_with_a_write() {
    quiet();
    for (before, person, noted) in [
        (None, false, false),
        (None, true, false),
        (Some("old=1\n"), false, false),
        (Some("old=1\n"), true, true),
    ] {
        let sys = mac_with(COPY, before);
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = person;
        let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
        let sel: Vec<&commands::Row> = rows.iter().collect();
        let done = commands::apply_selected(&ctx, &mut state, &sel, person).unwrap();
        let notes = done.notes.join("\n");
        assert_eq!(notes.contains("undo cannot"), noted, "{notes}");
    }
}

#[test]
fn a_file_stays_ordinary_when_heimr_could_not_write_it() {
    quiet();
    let sys = mac_with(COPY, Some("old=1\n"));
    status(&sys);
    sys.fail_once(&format!("write {MAC}"));
    assert_eq!(applied(&sys), 1);
    assert_eq!(mac_text(&sys), "old=1\n");
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    sys.add_file(Path::new(REPO), b"new=1\n");
    let (ctx, _) = load(&sys);
    assert!(!secrets::holds_values(&ctx, ".npmrc"));
}

#[test]
fn two_commands_at_once_keep_what_the_other_one_noted() {
    quiet();
    let sys = mac_with(COPY, Some(FILLED));
    status(&sys);
    let (ctx, _) = load(&sys);
    let mut first = seen::Seen::open(&ctx);
    assert_eq!(applied(&sys), 0);
    let template = Template::parse("x={{secret op://v/i/a}}").unwrap();
    let places = template.values(b"x=other").unwrap();
    first.noticed(".other", ("copy", b"x=other"), &places);
    let mut second = seen::Seen::open(&ctx);
    first.forget(".npmrc");
    second.noticed(".third", ("copy", b"x=other"), &places);
    let now = seen::Seen::open(&ctx);
    let known = [".npmrc", ".other", ".third"].map(|rel| now.knows(rel));
    assert_eq!(known, [false, true, true]);
}

#[test]
fn nothing_is_filled_in_when_heimr_cannot_note_it() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.add_symlink(Path::new(STORE), b"");
    assert_eq!(applied(&sys), 1);
    assert!(sys.file(Path::new(MAC)).is_none());
}

const ZSHRC: &str = "/Users/test/.zshrc";
const ZSHRC_COPY: &str = "/repo/files/home/.zshrc";

fn capture_all(sys: &FakeSystem) -> i32 {
    let (mut ctx, mut state) = load(sys);
    ctx.interactive = true;
    let options = CaptureOptions::default().yes(true).all(true);
    commands::capture_to(&ctx, &mut state, Some("files"), None, options).unwrap()
}

fn with_reference(sys: &FakeSystem, path: &str) -> anyhow::Result<i32> {
    let given = ["op://Private/npm/token".to_string()];
    add_of(sys, path, FileOptions::default().secrets(&given))
}

#[test]
fn a_value_in_a_file_that_moved_is_refused_until_it_is_a_reference() {
    quiet();
    let sys = mac_with(KEYED, None);
    assert_eq!(applied(&sys), 0);
    let moved = "/Users/test/.config/npm/npmrc";
    sys.rename(Path::new(MAC), Path::new(moved)).unwrap();
    let (ctx, mut state) = load(&sys);
    edit::files_remove(&ctx, &mut state, "~/.npmrc", None).unwrap();
    for plain in [false, true] {
        let options = FileOptions::default().plain(plain);
        let why = add_of(&sys, "~/.config/npm/npmrc", options).unwrap_err();
        let why = format!("{why:#}");
        let way = "`heimr files add ~/.config/npm/npmrc --secret op://Private/npm/token`";
        assert!(why.contains(way) && !why.contains(VALUE), "{why}");
        nothing_leaked(&sys, VALUE);
    }
    assert_eq!(with_reference(&sys, "~/.config/npm/npmrc").unwrap(), 0);
    let copy = sys.file_text(Path::new("/repo/files/home/.config/npm/npmrc"));
    assert_eq!(copy.unwrap(), KEYED);
    nothing_leaked(&sys, VALUE);
}

const COPIES: [&str; 2] = ["files/home/.npmrc", "files/home/.zshrc"];

fn copied_value() -> FakeSystem {
    let sys = mac_with(KEYED, None);
    sys.add_file(Path::new(ZSHRC_COPY), b"a=1\n");
    assert_eq!(applied(&sys), 0);
    committed(&sys, &COPIES);
    let line = format!("a=1\nexport PROXY_PASS={VALUE}\n");
    sys.add_file(Path::new(ZSHRC), line.as_bytes());
    sys
}

#[test]
fn a_value_copied_into_another_managed_file_is_refused() {
    quiet();
    let sys = copied_value();
    assert_eq!(status(&sys), Status::InSync);
    assert_eq!(capture_all(&sys), 1);
    assert_eq!(sys.file_text(Path::new(ZSHRC_COPY)).unwrap(), "a=1\n");
    nothing_leaked(&sys, VALUE);
    let mac = sys.file(Path::new(ZSHRC)).unwrap();
    assert!(!kept_text(&sys).contains(&sha256(&mac)));
    let (ctx, state) = load(&sys);
    let rows = commands::collect(&ctx, &state, Some("files"), None).unwrap();
    let row = rows.iter().find(|r| r.entry.key() == "files/.zshrc");
    let canon = row.unwrap().entry.mac_canon();
    assert!(canon.starts_with("sha256:other-"), "{canon}");
    assert!(!journal::may_keep(&ctx, ".zshrc", &mac));
    assert_eq!(with_reference(&sys, "~/.zshrc").unwrap(), 0);
    let copy = sys.file_text(Path::new(ZSHRC_COPY)).unwrap();
    assert_eq!(
        copy,
        "a=1\nexport PROXY_PASS={{secret op://Private/npm/token}}\n"
    );
    nothing_leaked(&sys, VALUE);

    let sys = copied_value();
    sys.add_file(Path::new(ZSHRC_COPY), b"a=2\n");
    assert_eq!(applied(&sys), 0);
    records_free_of(&sys, VALUE);
    assert_eq!(sys.file_text(Path::new(ZSHRC)).unwrap(), "a=2\n");
}

#[test]
fn shown_copied_value_scenario() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let sys = copied_value();
        let (ctx, mut state) = load(&sys);
        commands::diff(&ctx, &mut state, Some("files"), None).unwrap();
        capture_all(&sys);
    }
}

#[test]
fn a_diff_hides_a_value_that_came_from_another_file() {
    let out = printed!("shown_copied_value_scenario");
    assert!(out.contains("1 line on this Mac"), "{out}");
    assert!(out.contains("--secret op://Private/npm/token"), "{out}");
    assert!(!out.contains(VALUE), "{out}");
}

#[test]
fn every_reference_a_file_needs_is_in_the_command() {
    quiet();
    let sys = two_values();
    let line = "a=alpha-value-1111 b=bravo-value-2222\n";
    sys.add_file(Path::new(ZSHRC), line.as_bytes());
    let way = "--secret op://v/i/a --secret op://v/i/b`";
    let why = add_of(&sys, "~/.zshrc", FileOptions::default()).unwrap_err();
    assert!(format!("{why:#}").contains(way), "{why:#}");
    let one = ["op://v/i/a".to_string()];
    let why = add_of(&sys, "~/.zshrc", FileOptions::default().secrets(&one)).unwrap_err();
    assert!(format!("{why:#}").contains(way), "{why:#}");
    let both = ["op://v/i/a".to_string(), "op://v/i/b".to_string()];
    add_of(&sys, "~/.zshrc", FileOptions::default().secrets(&both)).unwrap();
    assert_eq!(
        sys.file_text(Path::new(ZSHRC_COPY)).unwrap(),
        "a={{secret op://v/i/a}} b={{secret op://v/i/b}}\n"
    );
}

#[test]
fn text_that_only_looks_like_a_value_raises_no_alarm() {
    quiet();
    for (value, held, mac) in [
        ("letmein", "a=1\n", "a=1\nx=letmein\n"),
        ("postgres", "a=1\n", "a=1\nbrew install postgresql@18\n"),
        (
            "db.example.com",
            "Host db.example.com\n",
            "Host db.example.com\nx=1\n",
        ),
        (
            "db.example.com",
            "Host db.example.com",
            "Host db.example.com\nx=1\n",
        ),
    ] {
        let sys = mac_with(KEYED, None);
        sys.set_output(OP, 0, value);
        sys.add_file(Path::new(ZSHRC_COPY), held.as_bytes());
        assert_eq!(applied(&sys), 0);
        sys.add_file(Path::new(ZSHRC), mac.as_bytes());
        assert_eq!(capture_all(&sys), 0, "{value}");
        assert_eq!(sys.file_text(Path::new(ZSHRC_COPY)).unwrap(), mac);
    }
}

#[test]
fn a_value_in_a_setting_stays_on_this_mac() {
    quiet();
    let sys = mac_with(KEYED, None);
    assert_eq!(applied(&sys), 0);
    let config = format!(
        "{LISTED}\n[defaults.\"dev.t\"]\nlogin = \"x\"\nsize = 1\n\n[defaults_whole]\n\"dev.w\" = \"defaults/dev.w.plist\"\n"
    );
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let kept = Path::new("/repo/defaults/dev.w.plist");
    let empty = plistutil::to_xml(&plist::Value::Dictionary(Default::default())).unwrap();
    sys.add_file(kept, &empty);
    let mut one = plist::Dictionary::new();
    one.insert("login".into(), format!("me:{VALUE}@host").into());
    one.insert("size".into(), 2.into());
    let mut whole = plist::Dictionary::new();
    whole.insert("deep".into(), plist::Value::Array(vec![VALUE.into()]));
    for (domain, value) in [("dev.t", one), ("dev.w", whole)] {
        let value = plist::Value::Dictionary(value);
        sys.set_plist(&format!("defaults export {domain} -"), &value);
    }
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = CaptureOptions::default().yes(true).all(true);
    let code = commands::capture_to(&ctx, &mut state, Some("defaults"), None, options);
    assert_eq!(code.unwrap(), 1);
    assert!(text(&sys).contains("size = 2"), "{}", text(&sys));
    nothing_leaked(&sys, VALUE);
    assert_eq!(sys.file(kept).unwrap(), empty);

    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = ApplyOptions::default().yes(true).all(true);
    commands::apply(&ctx, &mut state, Some("defaults"), None, options).unwrap();
    for file in sys.list_files(Path::new("/state.undo")).unwrap() {
        let kept = sys
            .file_text(&Path::new("/state.undo").join(&file))
            .unwrap();
        assert!(!kept.contains(VALUE), "{kept}");
    }
}

#[test]
fn a_shorter_password_or_one_with_the_text_between_is_written_again() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.set_output(OP, 0, "Winter-2026-old");
    assert_eq!(applied(&sys), 0);
    sys.set_output(OP, 0, "Winter-2026");
    assert_eq!(status(&sys), Status::InSync);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    assert_eq!(mac_text(&sys), FILLED.replace(VALUE, "Winter-2026"));

    let copy = "dsn={{secret op://v/i/a}}@{{secret op://v/i/b}}/db\n";
    let sys = mac_with(copy, None);
    sys.set_output(READ_A, 0, "pass@word-1111");
    sys.set_output(READ_B, 0, "db.example.com");
    assert_eq!(applied(&sys), 0);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    sys.set_output(READ_A, 0, "pass@word-2222");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    assert_eq!(mac_text(&sys), "dsn=pass@word-2222@db.example.com/db\n");
    sys.set_output(READ_A, 0, "pass@word-3333");
    sys.add_file(Path::new(MAC), b"dsn=pass@word-3333@db.example.com/db\n");
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), copy);
    assert_eq!(status(&sys), Status::InSync);

    let sys = mac_with(copy, Some("dsn=pass@word-1111@db.example.com/db\n"));
    sys.set_output(READ_A, 0, "pass@word-1111");
    sys.set_output(READ_B, 0, "db.example.com");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0, "heimr knows no value yet");
}

#[test]
fn a_file_that_was_deleted_after_a_refusal_is_written_again() {
    quiet();
    let copy = "export TOKEN={{secret op://v/i/a}}\n";
    let sys = mac_with(copy, None);
    sys.set_output(READ_A, 0, "alpha-value-1111");
    assert_eq!(applied(&sys), 0);
    sys.add_file(
        Path::new(MAC),
        b"export TOKEN=alpha-value-1111; export EDITOR=vim\n",
    );
    assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
    sys.remove(Path::new(MAC)).unwrap();
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let options = ApplyOptions::default().yes(true);
    commands::apply(&ctx, &mut state, Some("files"), Some("~/.npmrc"), options).unwrap();
    assert_eq!(mac_text(&sys), "export TOKEN=alpha-value-1111\n");
}

const NO_ITEM: &str = "[ERROR] could not read secret: \"i\" isn't an item in the \"v\" vault";

#[test]
fn a_reference_that_no_longer_exists_does_not_hold_up_a_clean_file() {
    quiet();
    let sys = two_values();
    sys.set_output_full(READ_A, 1, "", NO_ITEM);
    let host = "host={{secret op://v/i/b}}\n";
    sys.add_file(Path::new(REPO), host.as_bytes());
    sys.add_file(Path::new(MAC), b"host=bravo-value-2222\nx=1\n");
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let notes = while_text_is(&ctx, Text::Allowed, || notes_of_capture(&ctx, None));
    assert!(
        notes.contains("op://v/i/a") && notes.contains("no longer exists"),
        "{notes}"
    );
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{host}x=1\n"));

    let sys = two_values();
    sys.set_output_full(READ_A, 1, "", NO_ITEM);
    sys.set_output("op read --no-newline op://v/i2/a", 0, "alpha-value-1111");
    let copy = TWO.replace("i/a", "i2/a");
    sys.add_file(Path::new(REPO), copy.as_bytes());
    let mac = format!("{}x=1\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), mac.as_bytes());
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{copy}x=1\n"));

    for (code, said) in [
        (
            1,
            "could not find one item: more than one item matches \"i\"",
        ),
        (7, ""),
    ] {
        let sys = left_the_copy();
        sys.set_output_full(READ_A, code, "", said);
        sys.add_file(Path::new(MAC), b"host=bravo-value-2222\nx=1\n");
        refused(&sys, "`heimr apply files ~/.npmrc`", "alpha-value-1111");
        assert_eq!(applied(&sys), 0, "the way the message names");
        assert_eq!(mac_text(&sys), "host=bravo-value-2222\n");
    }
    let sys = left_the_copy();
    sys.set_output_full(READ_A, 1, "", NO_ITEM);
    refused(&sys, "op://v/i/a", "alpha-value-1111");
}

const ONE: &str = "machine one login me password {{secret op://v/i/a}}\n";
const OTHER: &str = "machine two login me password {{secret op://v/i/b}}\n";

fn same_value_twice() -> FakeSystem {
    let sys = mac_with(&format!("{ONE}{OTHER}"), None);
    sys.set_output(READ_A, 0, "shared-pass-1");
    sys.set_output(READ_B, 0, "shared-pass-1");
    assert_eq!(applied(&sys), 0);
    sys
}

#[test]
fn a_line_keeps_its_own_reference_wherever_it_moves() {
    quiet();
    let line = |name: &str| format!("machine {name} login me password shared-pass-1\n");
    let (one, two) = (line("one"), line("two"));
    for (mac, repo) in [
        (format!("{two}{one}"), format!("{OTHER}{ONE}")),
        (
            format!("{two}x=1\n{one}{one}"),
            format!("{OTHER}x=1\n{ONE}{ONE}"),
        ),
    ] {
        let sys = same_value_twice();
        sys.add_file(Path::new(MAC), mac.as_bytes());
        assert_eq!(captured(&sys), 0);
        assert_eq!(repo_text(&sys), repo);
        sys.set_output(READ_A, 0, "rotated-for-one");
        assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
        let rotated = mac.replace(&one, &one.replace("shared-pass-1", "rotated-for-one"));
        assert_eq!(mac_text(&sys), rotated);
    }
    let three = line("three");
    for mac in [
        format!("{two}{three}"),
        format!("{one}{two}{three}"),
        two.clone(),
        format!("{three}{three}"),
    ] {
        let sys = same_value_twice();
        sys.add_file(Path::new(MAC), mac.as_bytes());
        refused(
            &sys,
            "cannot determine which place belongs to which",
            "shared-pass-1",
        );
        let by_hand = mac
            .replace(&one, ONE)
            .replace(&two, OTHER)
            .replace("shared-pass-1", "{{secret op://v/i/c}}");
        sys.add_file(Path::new(REPO), by_hand.as_bytes());
        assert_eq!(status(&sys), Status::InSync, "the way the message names");
    }
}

#[test]
fn a_reference_given_for_a_new_line_goes_there() {
    quiet();
    let sys = mac_with(ONE, None);
    sys.set_output(READ_A, 0, "shared-pass-1");
    sys.set_output(READ_B, 0, "shared-pass-1");
    assert_eq!(applied(&sys), 0);
    let mac = "machine two login me password shared-pass-1\nmachine one login me password shared-pass-1\n";
    sys.add_file(Path::new(MAC), mac.as_bytes());
    let why = added(&sys, &["op://v/i/b"], None).unwrap_err().to_string();
    let way = "nothing was changed; commit it with `heimr commit` or move it away, then add";
    committed(&sys, &[""; 0]);
    let open = added(&sys, &["op://v/i/b"], None).unwrap_err().to_string();
    assert!(
        why.contains("nothing was changed") && open.contains(way),
        "{open}"
    );
    assert_eq!(repo_text(&sys), ONE);
    committed(&sys, &COPIES);
    assert_eq!(added(&sys, &["op://v/i/b"], None).unwrap(), 0);
    assert_eq!(repo_text(&sys), format!("{OTHER}{ONE}"));

    let sys = mac_with(ONE, Some(mac));
    sys.remove(Path::new(REPO)).unwrap();
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    sys.set_output(READ_A, 0, "shared-pass-1");
    sys.set_output(READ_B, 0, "shared-pass-1");
    let why = added(&sys, &["op://v/i/a", "op://v/i/b"], None).unwrap_err();
    assert!(format!("{why:#}").contains("add the file with one of them"));
    assert_eq!(added(&sys, &["op://v/i/a"], None).unwrap(), 0);
}

#[test]
fn a_reference_given_for_a_line_the_copy_already_has_goes_there() {
    quiet();
    let copy = "A=1\nDB={{secret op://v/i/a}}\nKEY=bravo-value-2222\n";
    let new = copy.replace("KEY=bravo-value-2222", "KEY={{secret op://v/i/b}}");
    for given in [&["op://v/i/b"][..], &["op://v/i/a", "op://v/i/b"]] {
        for more in ["", "x=1\n"] {
            let sys = edited_copy(copy, "");
            assert_eq!(applied(&sys), 0);
            if !more.is_empty() {
                committed(&sys, &COPIES);
            }
            let mac = format!("{}{more}", mac_text(&sys));
            sys.add_file(Path::new(MAC), mac.as_bytes());
            assert_eq!(added(&sys, given, None).unwrap(), 0, "{given:?}");
            assert_eq!(repo_text(&sys), format!("{new}{more}"));
            assert_eq!(mac_text(&sys), mac);
            assert_eq!(status(&sys), Status::InSync);
        }
    }
    let sys = edited_copy(copy, "");
    assert_eq!(applied(&sys), 0);
    assert_eq!(added(&sys, &["op://v/i/a"], None).unwrap(), 0);
    assert_eq!(repo_text(&sys), copy);
}

#[test]
fn a_reference_given_for_a_line_that_already_has_one_goes_there_too() {
    quiet();
    for copy in [
        "alias r=\"rel --token {{secret op://v/i/a}} --db-pass bravo-value-2222\"\nx=1\n",
        "\"args\": [\"--db-pass\", \"bravo-value-2222\", \"--key\", \"{{secret op://v/i/a}}\"]\n",
        "a={{secret op://v/i/a}} bravo-value-2222 b={{secret op://v/i/a}}\nx=1",
        "a={{secret op://v/i/a}} b=bravo-value-2222\na={{secret op://v/i/a}} b=bravo-value-2222\n",
    ] {
        let new = copy.replace("bravo-value-2222", "{{secret op://v/i/b}}");
        for given in [&["op://v/i/b"][..], &["op://v/i/a", "op://v/i/b"]] {
            let sys = edited_copy(copy, "");
            assert_eq!(applied(&sys), 0);
            let mac = mac_text(&sys);
            assert_eq!(added(&sys, given, None).unwrap(), 0, "{given:?}: {copy}");
            assert_eq!(repo_text(&sys), new);
            assert_eq!(mac_text(&sys), mac);
            assert_eq!(status(&sys), Status::InSync);
        }
    }
    let copy = "a={{secret op://v/i/a}} b=xbravo-value-2222\n";
    let sys = edited_copy(copy, "");
    assert_eq!(applied(&sys), 0);
    assert!(added(&sys, &["op://v/i/b"], None).is_err());
    assert_eq!(repo_text(&sys), copy);
}

#[test]
fn the_last_line_of_the_copy_stays_text_when_something_follows() {
    quiet();
    let copy = "password={{secret op://v/i/a}}\nuser=postgres";
    let sys = mac_with(copy, None);
    sys.set_output(READ_A, 0, "postgres");
    assert_eq!(applied(&sys), 0);
    let mac = format!("{}\nx=1\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), mac.as_bytes());
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), format!("{copy}\nx=1\n"));

    let sys = mac_with("password={{secret op://v/i/a}}", None);
    sys.set_output(READ_A, 0, "postgres");
    assert_eq!(applied(&sys), 0);
    sys.add_file(Path::new(MAC), b"password=postgres\r\nx=1\r\n");
    assert_eq!(captured(&sys), 0);
    assert_eq!(repo_text(&sys), "password={{secret op://v/i/a}}\r\nx=1\r\n");
}

#[test]
fn files_add_takes_over_a_copy_that_was_put_there_by_hand() {
    quiet();
    let sys = mac_with(FILLED, Some(FILLED));
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    committed(&sys, &[""; 0]);
    assert_eq!(added(&sys, &["op://Private/npm/token"], None).unwrap(), 0);
    assert_eq!(repo_text(&sys), COPY);
    nothing_leaked(&sys, VALUE);

    let sys = mac_with("mine=1\n", Some(FILLED));
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    committed(&sys, &[""; 0]);
    let why = added(&sys, &["op://Private/npm/token"], None).unwrap_err();
    assert!(format!("{why:#}").contains("differs from the file on this Mac"));
    assert_eq!(repo_text(&sys), "mine=1\n");
}

#[test]
fn a_value_is_found_at_any_place_of_a_line() {
    quiet();
    let sys = mac_with(TWO, None);
    sys.set_output(READ_A, 0, "alpha-väl-1111");
    sys.set_output(READ_B, 0, "bravo-value-longer-2222");
    assert_eq!(applied(&sys), 0);
    let (ctx, _) = load(&sys);
    let found = |text: &str| seen::Seen::open(&ctx).found(None, &[text], &[]);
    for text in [
        "alpha-väl-1111",
        "ü alpha-väl-1111",
        "x=-palpha-väl-1111;y",
        "\0\u{fffd}ü\nalpha-väl-1111\r",
    ] {
        assert_eq!(found(text), ["op://v/i/a"], "{text:?}");
    }
    assert_eq!(found("alpha-väl-111\n1"), Vec::<String>::new());
    assert_eq!(
        found("bravo-value-longer-2222alpha-väl-1111"),
        ["op://v/i/a", "op://v/i/b"]
    );
}

#[test]
fn a_terminal_profile_with_a_value_keeps_its_file_out() {
    quiet();
    let sys = mac_with(KEYED, None);
    assert_eq!(applied(&sys), 0);
    let shell = |command: &str| {
        let mut profile = plist::Dictionary::new();
        profile.insert("CommandString".into(), command.into());
        plist::Value::Dictionary(profile)
    };
    let settings = |profiles: &[(&str, plist::Value)]| {
        let profiles = profiles.iter().cloned();
        let profiles: plist::Dictionary = profiles.map(|(n, v)| (n.to_string(), v)).collect();
        let mut all = plist::Dictionary::new();
        all.insert("Window Settings".into(), plist::Value::Dictionary(profiles));
        plist::Value::Dictionary(all)
    };
    let capture = |id: Option<&str>| {
        let (mut ctx, mut state) = load(&sys);
        ctx.interactive = true;
        let options = CaptureOptions::default().yes(true).all(id.is_none());
        commands::capture_to(&ctx, &mut state, Some("terminal"), id, options)
    };
    let login = shell(&format!("login {VALUE}"));
    let key = "defaults export com.apple.Terminal -";
    sys.set_plist(key, &settings(&[("Mine", shell("top")), ("Login", login)]));
    for id in [None, Some("profile/Login"), Some("profile/Mine")] {
        let _ = capture(id);
        nothing_leaked(&sys, VALUE);
    }
    let kept = Path::new("/repo/files/defaults/com.apple.Terminal.plist");
    let kept = plistutil::parse_dict(&sys.file(kept).unwrap());
    let profiles = kept["Window Settings"].as_dictionary().unwrap();
    assert_eq!(profiles.keys().collect::<Vec<_>>(), ["Mine"]);
}

fn zshrc_text(sys: &FakeSystem) -> String {
    sys.file_text(Path::new(ZSHRC_COPY)).unwrap()
}

fn stays_out_of_zshrc(sys: &FakeSystem) {
    let held = zshrc_text(sys);
    assert_eq!(capture_all(sys), 1);
    assert_eq!(zshrc_text(sys), held);
    assert!(!held.contains(VALUE) && !kept_text(sys).contains(VALUE));
    let mac = sys.file(Path::new(ZSHRC)).unwrap();
    let (ctx, _) = load(sys);
    assert!(!journal::may_keep(&ctx, ".zshrc", &mac));
    let setting = plist::Value::String(VALUE.into());
    assert!(!secrets::in_setting(&ctx, &setting, None).is_empty());
}

#[test]
fn a_value_stays_known_after_it_left_its_first_file() {
    quiet();
    for (text, now) in [
        ("${NPM_TOKEN}", Status::Capture),
        ("other-value-9999", Status::InSync),
    ] {
        let sys = copied_value();
        let mac = format!("color=true\nkey={text}\n");
        sys.add_file(Path::new(MAC), mac.as_bytes());
        assert_eq!(status(&sys), now);
        stays_out_of_zshrc(&sys);
    }

    let sys = copied_value();
    sys.set_output(OP, 0, "npm-value-new");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    stays_out_of_zshrc(&sys);
    sys.set_output(OP, 0, "npm-value-newer");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    stays_out_of_zshrc(&sys);

    let sys = copied_value();
    sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
    sys.add_file(Path::new(MAC), b"color=true\n");
    let plain = FileOptions::default().plain(true);
    assert_eq!(add_of(&sys, "~/.npmrc", plain).unwrap(), 0);
    stays_out_of_zshrc(&sys);
    assert_eq!(status(&sys), Status::InSync);
    stays_out_of_zshrc(&sys);
}

#[test]
fn a_filler_in_the_place_of_a_value_may_stand_anywhere() {
    quiet();
    for (text, free) in [
        ("CHANGEME", true),
        ("your-token-here", true),
        ("<paste_the_key>", true),
        ("xxxxxxxxxxxx", true),
        ("xxxx-xxxx-xxxx", true),
        ("npm_CHANGEME", true),
        ("YOUR_NPM_TOKEN", true),
        ("<npm token>", true),
        ("replace-with-npm-token", true),
        ("github_your_token", true),
        ("mind-your-own-garden", false),
        ("mind-your-own-token", false),
        ("none-of-your-business", false),
        ("your-secret-garden", false),
        ("paste-horse-battery", false),
        ("disabled", true),
        ("undefined", true),
        ("your-token-4712", false),
        ("hidden-dragon-tiger", false),
        ("CHANGEME-4712", false),
        ("correct-horse-battery", false),
        ("other-value-9999", false),
    ] {
        for refresh in [false, true] {
            let sys = copied_value();
            let mac = format!("color=true\nkey={text}\n");
            sys.add_file(Path::new(MAC), mac.as_bytes());
            assert_eq!(status(&sys), Status::InSync);
            let (ctx, _) = load(&sys);
            let seen = seen::Seen::open(&ctx);
            assert!(seen.filled_from(".npmrc", mac.as_bytes()).is_none());
            if refresh {
                assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
                assert!(mac_text(&sys).contains(VALUE), "{text}");
            }
            let line = format!("a=1\npassword = {text}\n");
            sys.add_file(Path::new(ZSHRC), line.as_bytes());
            let done = add_of(&sys, "~/.zshrc", FileOptions::default());
            assert_eq!(done.is_ok(), free, "{text} {refresh}: {done:?}");
        }
    }
}

#[test]
fn a_value_that_was_there_before_heimr_stays_known_too() {
    quiet();
    let sys = mac_with(KEYED, Some(&KEYED.replace(PLACE, VALUE)));
    sys.add_file(Path::new(ZSHRC_COPY), b"a=1\n");
    assert_eq!(status(&sys), Status::InSync);
    sys.add_file(Path::new(MAC), b"color=true\nkey=${NPM_TOKEN}\n");
    let line = format!("a=1\nexport T={VALUE}\n");
    sys.add_file(Path::new(ZSHRC), line.as_bytes());
    assert_eq!(status(&sys), Status::Capture);
    stays_out_of_zshrc(&sys);
    sys.add_file(Path::new(ZSHRC), b"a=1\nexport T=${NPM_TOKEN}\n");
    assert_eq!(capture_all(&sys), 1, "only .npmrc is left out");
    assert_eq!(zshrc_text(&sys), "a=1\nexport T=${NPM_TOKEN}\n");
}

const PLACE: &str = "{{secret op://Private/npm/token}}";

#[test]
fn the_values_of_earlier_files_are_bounded_and_older_notes_stay_readable() {
    quiet();
    let sys = copied_value();
    let store = Path::new(STORE);
    let read =
        || -> serde_json::Value { serde_json::from_slice(&sys.file(store).unwrap()).unwrap() };
    let mut older = read();
    older.as_object_mut().unwrap().remove("retired").unwrap();
    sys.add_file_mode(store, older.to_string().as_bytes(), 0o600);
    stays_out_of_zshrc(&sys);
    let mut full = read();
    let mark = full["files"][".npmrc"]["Air"]["values"][0].clone();
    let many = (0..600).map(|i| {
        let mut mark = mark.clone();
        mark["seal"] = format!("{i:064x}").into();
        mark
    });
    full["retired"] = many.collect();
    sys.add_file_mode(store, full.to_string().as_bytes(), 0o600);
    sys.set_output(OP, 0, "npm-value-new");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
    let kept = read()["retired"].as_array().unwrap().clone();
    assert_eq!(kept.len(), 500);
    assert_eq!(kept.last(), Some(&mark), "the latest one remains");
    stays_out_of_zshrc(&sys);
}

fn listed_as_not_secret(sys: &FakeSystem) {
    let config = format!("{LISTED}not_secret = [\"op://Private/npm/token\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
}

#[test]
fn a_reference_that_is_no_secret_may_stand_anywhere() {
    quiet();
    for retired in [false, true] {
        let sys = copied_value();
        if retired {
            sys.set_output(OP, 0, "npm-value-new");
            assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
        }
        let options = FileOptions::default();
        let why = add_of(&sys, "~/.zshrc", options).unwrap_err();
        let way = "add op://Private/npm/token to files.not_secret in heimr.toml";
        assert!(format!("{why:#}").contains(way), "{why:#}");
        listed_as_not_secret(&sys);
        let (ctx, _) = load(&sys);
        let setting = plist::Value::String(VALUE.into());
        assert!(secrets::in_setting(&ctx, &setting, None).is_empty());
        assert_eq!(capture_all(&sys), 0);
        assert!(zshrc_text(&sys).contains(VALUE));
        sys.remove(Path::new(MAC)).unwrap();
        assert_eq!(applied(&sys), 0);
        assert!(!mac_text(&sys).contains("{{"), "it is still filled in");
    }
}

#[test]
fn a_layer_takes_an_entry_off_the_list_and_check_reads_every_one() {
    quiet();
    let sys = copied_value();
    listed_as_not_secret(&sys);
    let own = "\n[machine.Air.files]\nnot_secret = [\"-op://Private/npm/token\"]\n";
    let config = format!("{}{own}", text(&sys));
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    stays_out_of_zshrc(&sys);
    let config = format!("{LISTED}not_secret = [\"op://Private/npm/token\"]\n");
    let (problems, _) = problems_with(&config, COPY);
    assert_eq!(problems, "");
    let config = format!("{LISTED}not_secret = [\"jane\", \"-op://a\"]\n");
    let (problems, _) = problems_with(&config, COPY);
    let why = "files.not_secret takes only references: \"jane\"";
    assert!(problems.contains(why), "{problems}");
    assert!(problems.contains("\"op://a\""), "{problems}");
}

#[test]
fn a_login_that_is_only_a_variable_is_none() {
    quiet();
    let exposed = |line: &str| {
        let copy = format!("{COPY}{line}\n");
        !problems_with(LISTED, &copy).0.is_empty()
    };
    let refused = |line: &str| {
        let text = format!("save=1\n{line}\n");
        heimr::areas::files::secret(".npmrc", text.as_bytes()).is_some()
    };
    for fine in [
        "//r/:_authToken=${NPM_TOKEN}",
        "//r/:_authToken = \"${npm_token}\"",
        "//r/:_password='$NPM_PASS'",
        "//r/:_authToken=\"$(op read op://v/i/a)\"",
    ] {
        assert!(!exposed(fine) && !refused(fine), "{fine}");
    }
    for bad in [
        "//r/:_authToken=${NPM_TOKEN}x",
        "//r/:_authToken=${NPM_TOKEN:-abc}",
        "//r/:_authToken=$ecret-1",
        "//r/:_authToken=$ecret1",
        "//r/:_authToken=${}",
        "//r/:_authToken=$(op read a)x",
        "//r/:_authToken=$(op read a",
        "//r/:_authToken=${1A}",
        "//r/:_authToken=abc",
        "//r/:_authToken=${A}\n//s/:_authToken=abc",
        "//r/:_authToken=${A}\n//s/:_auth=abc",
    ] {
        assert!(exposed(bad), "{bad}");
        assert!(refused(bad), "{bad}");
    }
}

const WORK: &str = "export A_TOKEN=\"{{secret op://v/i/a}}\"\nalias a=b\nalias c=d\n";
const GONE: &str = "[ERROR] could not read secret: could not find item in vault";

fn work_file(mac: &str) -> FakeSystem {
    let sys = mac_with(WORK, Some(mac));
    sys.set_output(READ_A, 0, "alpha-value-1111");
    sys.set_output(READ_B, 0, "bravo-value-2222");
    sys
}

const OWN_COPY: &str = "/repo/files/machines/Air/.npmrc";

#[test]
fn one_mac_gets_its_own_reference_in_the_place_of_the_shared_one() {
    quiet();
    let mac = "export A_TOKEN=\"bravo-value-2222\"\nalias mini=1\n";
    let sys = work_file(mac);
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let here = ctx.layer_from("here").unwrap();
    let notes = notes_of_capture(&ctx, Some(&here));
    assert!(notes.contains("lines 1 and 2 are new"), "{notes}");
    let way = "`heimr files add ~/.npmrc --to here --secret <reference>`";
    assert!(notes.contains(way), "{notes}");
    let apply = "`heimr apply files ~/.npmrc`";
    assert!(!notes.contains(apply), "it would drop the edits: {notes}");
    assert!(!notes.contains("bravo"), "{notes}");
    assert_eq!(added(&sys, &["op://v/i/b"], Some("here")).unwrap(), 0);
    let own = sys.file_text(Path::new(OWN_COPY)).unwrap();
    assert_eq!(
        own,
        mac.replace("bravo-value-2222", "{{secret op://v/i/b}}")
    );
    assert_eq!(repo_text(&sys), WORK);
    assert_eq!(status(&sys), Status::InSync);
}

#[test]
fn a_renamed_item_takes_the_place_of_the_old_one() {
    quiet();
    let sys = work_file(&WORK.replace("{{secret op://v/i/a}}", "bravo-value-2222"));
    sys.set_output_full(READ_A, 1, "", GONE);
    committed(&sys, &["files/home/.npmrc"]);
    sys.add_file(
        Path::new(MAC),
        format!("{}x=1\n", mac_text(&sys)).as_bytes(),
    );
    let (mut ctx, _) = load(&sys);
    ctx.interactive = true;
    let notes = notes_of_capture(&ctx, None);
    let way = "`heimr files add ~/.npmrc --secret <reference>`";
    assert!(notes.contains(way), "{notes}");
    assert_eq!(added(&sys, &["op://v/i/b"], None).unwrap(), 0);
    assert_eq!(
        repo_text(&sys),
        format!("{}x=1\n", WORK.replace("i/a", "i/b"))
    );
}

#[test]
fn a_file_that_loses_its_last_reference_says_how_to_store_it() {
    quiet();
    let sys = work_file("alias a=b\nalias mini=1\n");
    let why = format!("{:#}", added(&sys, &[], Some("here")).unwrap_err());
    let way = "put \"-.npmrc\" into the files.secrets of machine:Air, then `heimr files add ~/.npmrc --plain --to here`";
    assert!(why.contains(way), "{why}");
    let off = LISTED.replace(
        "[machine.Air]\n",
        "[machine.Air.files]\nsecrets = [\"-.npmrc\"]\n",
    );
    sys.add_file(Path::new("/repo/heimr.toml"), off.as_bytes());
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = true;
    let plain = FileOptions::default().plain(true);
    edit::files_add(&ctx, &mut state, "~/.npmrc", plain, Some("here")).unwrap();
    let (ctx, _) = load(&sys);
    assert_eq!(secrets::upkeep::notes(&ctx), Vec::<String>::new());
    sys.remove(Path::new(OWN_COPY)).unwrap();
    let (ctx, _) = load(&sys);
    let notes = secrets::upkeep::notes(&ctx).join("\n");
    assert!(notes.contains("does not list .npmrc for Air"), "{notes}");
}

#[test]
fn a_shared_copy_without_references_may_have_one_on_a_single_mac() {
    quiet();
    let config = "[machine.Air.files]\nsecrets = [\".npmrc\"]\n\n[machine.Mini]\n";
    let sys = mac_with("color=true\n", None);
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let missing = |sys: &FakeSystem| {
        let (ctx, _) = load(sys);
        commands::check(&ctx, false).unwrap()
    };
    assert_eq!(missing(&sys), 1);
    sys.add_file(Path::new(OWN_COPY), COPY.as_bytes());
    assert_eq!(missing(&sys), 0);
}

#[test]
fn refresh_leaves_a_link_and_names_apply() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let sys = mac_with(COPY, Some(FILLED));
        assert_eq!(applied(&sys), 0);
        let (mac, dots) = (Path::new(MAC), Path::new("/Users/test/.dots/npmrc"));
        sys.add_file_mode(dots, FILLED.as_bytes(), 0o600);
        sys.add_dir_link(mac, dots);
        sys.set_output(OP, 0, "npm-value-new");
        assert_eq!(refreshed(&sys, &["~/.npmrc"]).unwrap(), 1);
        assert!(sys.is_symlink(mac));
        assert_eq!(sys.file_text(dots).unwrap(), FILLED);
        return;
    }
    let out = printed!("refresh_leaves_a_link_and_names_apply");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way = "`heimr apply files ~/.npmrc` puts a file with the values in its place";
    assert!(out.contains(way), "{out}");
}

#[test]
fn refresh_names_apply_when_the_copy_has_another_reference() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        let sys = work_file("");
        assert_eq!(applied(&sys), 0);
        sys.add_file(Path::new(REPO), WORK.replace("i/a", "i/b").as_bytes());
        assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
        return;
    }
    let out = printed!("refresh_names_apply_when_the_copy_has_another_reference");
    assert!(out.contains("has other references"), "{out}");
    assert!(out.contains("heimr apply files ~/.npmrc"), "{out}");
}

const PAIR: &str =
    "alias c=\"curl -u {{secret op://v/i/a}}:{{secret op://v/i/b}} https://a\"\nx=1\ny=2\n";
const BOTH: &str = "x=1\nexport A_TOKEN=\"{{secret op://v/i/a}}\"\ny=2\nb={{secret op://v/i/b}}\n";

fn edited_copy(copy: &str, mac: &str) -> FakeSystem {
    let mac = mac.replace("<A>", "alpha-value-1111");
    let sys = work_file(&mac.replace("<B>", "bravo-value-2222"));
    sys.add_file(Path::new(REPO), copy.as_bytes());
    sys
}

#[test]
fn ordinary_edits_around_a_reference_are_captured() {
    quiet();
    for (copy, mac) in [
        (
            BOTH,
            "x=1\nexport B_TOKEN=\"<A>\"\nexport EDITOR=vim\ny=2\nb=<B>\n",
        ),
        (
            BOTH,
            "x=1\nexport A_TOKEN=\"Bearer <A>\" # work\ny=2\nb=<B>\n",
        ),
        (
            BOTH,
            "x=1\nexport A_TOKEN='<A>'; export EDITOR=vim\ny=2\nb=<B>\n",
        ),
        (
            BOTH,
            "x=1\nexport A_TOKEN=\"<A>\"\necho $A_TOKEN ${A_TOKEN:?no}\ny=2\nb=<B>\n",
        ),
        (BOTH, "x=1\n# export A_TOKEN=\"<A>\"\ny=2\nb=<B>\n"),
        (BOTH, "x=1\nexport A_TOKEN=\"token <A>\"\ny=3\nb=<B>\n"),
        (
            BOTH,
            "x=1\nexport A_TOKEN= # <A>\nA_TOKEN: [\"<A>\"]\ny=2\nb=<B>\n",
        ),
        (
            "Auth: Own {{secret op://v/i/a}}\nkey={{secret op://v/i/b}}\n",
            "Auth: Own <A>\nkey=<B>\nx=1\n",
        ),
        (
            "<token>{{secret op://v/i/a}}</token>\nb={{secret op://v/i/b}}\n",
            "<token><A></token> <!-- mine -->\nb=<B>\n",
        ),
        (
            "x=1\ntoken={{secret op://v/i/a}}\nb={{secret op://v/i/b}}\n",
            "x=1\nexport KEY=<A>\nurl=https://me:<B>@new.host\n",
        ),
        (
            "url=https://old.host/?token={{secret op://v/i/a}}\nb={{secret op://v/i/b}}\n",
            "url=https://new.host/a?token=<A>&c=2\n# mine: b=<B>\n",
        ),
        (
            "url = https://{{secret op://v/i/a}}@a\nb = {{secret op://v/i/b}}\n",
            "url = https://<A>@b/c\nurl = https://b\nb = <B>\n",
        ),
        (
            BOTH,
            "x=1\nexport A_TOKEN=${OTHER}\nexport OLD_A=\"<A>\"\ny=2\nb=<B>\n",
        ),
        (
            PAIR,
            "alias c=\"curl -u <A>:<B> --silent https://b\"\nx=1\ny=2\nurl=https://b\n",
        ),
        (
            PAIR,
            "U=<A>\nP=<B>\nx=1\ny=2\nalias c=\"curl -u <A>:$P https://a\"\n",
        ),
        (
            "url = https://{{secret op://v/i/a}}@a\nb = {{secret op://v/i/b}}\n",
            "url = https://alpha-value-1111@a\nb = <B>\nurl = https://b\n",
        ),
        (
            "- x\n- {{secret op://v/i/a}}\n- {{secret op://v/i/b}}\n",
            "- x\n- <A>\n- <B>\n- c\n",
        ),
    ] {
        let sys = edited_copy(copy, mac);
        assert_eq!(captured(&sys), 0, "{mac}");
        let stored = repo_text(&sys);
        assert!(!stored.contains("value-"), "{stored}");
        assert_ne!(stored, copy);
    }
}

const NEW_ONE: &str = "kX9vQ2mL7pR4tB8n";

fn applied_then_edited(copy: &str, mac: &str) -> FakeSystem {
    let sys = edited_copy(copy, "");
    assert_eq!(applied(&sys), 0);
    let mac = mac.replace("<A>", "alpha-value-1111");
    sys.add_file(Path::new(MAC), mac.as_bytes());
    sys
}

#[test]
fn a_line_that_moved_keeps_its_reference() {
    quiet();
    for (copy, mac) in [
        (
            "a=1\nexport T=<R>\nb=2",
            "a=1\nexport PAGER=less\nb=2\nexport T=<A>",
        ),
        (
            "[a]\ntoken = <R>\nuser = me",
            "[a]\nhost = h.io\nuser = me\ntoken = <A>",
        ),
        (
            "Host a\n  SetEnv T=<R>\n  User me",
            "Host a\n  Port 22\n  User me\n  SetEnv T=<A>",
        ),
        (
            "{\n  \"a\": 1,\n  \"token\": \"<R>\"\n}",
            "{\n  \"token\": \"<A>\",\n  \"a\": 1,\n  \"theme\": \"dark\"\n}",
        ),
        (
            "# mine\nexport A=<R>\n\n# paths\nc=1",
            "# editor\nexport E=vim\n\n# paths\nc=1\n\n# mine\nexport A=<A>",
        ),
        ("a=1\ntool -p <R>\nb=2", "a=1\nls -la\nb=2\ntool -p <A>"),
        (
            "a=1\nhttps://me:<R>@h\nb=2",
            "a=1\nhttps://i\nb=2\nhttps://me:<A>@h",
        ),
    ] {
        let copy = format!("{copy}\n").replace("<R>", "{{secret op://v/i/a}}");
        let sys = applied_then_edited(&copy, &format!("{mac}\n"));
        assert_eq!(captured(&sys), 0, "{mac}");
        let stored = mac.replace("<A>", "{{secret op://v/i/a}}");
        assert_eq!(repo_text(&sys), format!("{stored}\n"));
    }
}

#[test]
fn settings_around_a_reference_are_captured() {
    quiet();
    for (copy, mac) in [
        (
            "//npm.acme.com/:_authToken=<R>",
            "//npm.acme.com/:_authToken=<A>\nproxy=http://proxy.acme.com:8080",
        ),
        (
            "//npm.acme.org/:_authToken=<R>",
            "//npm.acme.org/:_authToken=<A>\ninit-author-url=https://me.org:8443/",
        ),
        (
            "header = \"Authorization: <R>\"",
            "header = \"Authorization: <A>\"\nheader = \"Accept: json\"",
        ),
        (
            "Environment=TOKEN=<R>",
            "Environment=TOKEN=<A>\nEnvironment=DEBUG=1",
        ),
        ("- env: TOKEN=<R>", "- env: TOKEN=<A>\n- env: DEBUG=1"),
        ("user = me:<R>", "user = me:<A>\n[other]\nuser = $USER"),
        ("user = me:<R>", "user = you:<A>"),
        (
            "machine a login b password <R>",
            "machine a login c password <A>",
        ),
        (
            "{\"env\": {\"TOKEN\": \"<R>\"}}",
            "{\"env\": {\"DEBUG\": 1, \"TOKEN\": \"<A>\"}}",
        ),
        ("export T=<R>", "[ -n \"$SSH\" ] && export T=<A>"),
        ("export T=<R>", "typeset -gx T=\"<A>\""),
        ("export T=<R>", "set -gx T <A>"),
        ("app --key <R>", "app --region eu-1 --key <A>"),
        ("app --key <R>", "exec app --key <A>"),
        ("tool -p <R>", "tool -p <A>\nmkdir folder"),
        ("token: <R>", "token:\n  value: <A>"),
        ("token: <R>", "api-token: <A>\nlong-settings:\n  a: 1"),
        ("token: <R>", "api-token: <A>\n# \u{e000} the token is here"),
        ("h.io:5432:db:me:<R>", "h.io:5432:db:me:<A>\nhost:1:x:y:*"),
    ] {
        let copy = copy.replace("<R>", "{{secret op://v/i/a}}");
        let sys = edited_copy(&format!("{copy}\nx=1\n"), &format!("{mac}\nx=1\n"));
        assert_eq!(captured(&sys), 0, "{mac}");
        let filled = repo_text(&sys).replace("{{secret op://v/i/a}}", "<A>");
        assert_eq!(filled, format!("{mac}\nx=1\n"));
    }
}

#[test]
fn ordinary_words_around_a_moved_reference_are_captured() {
    quiet();
    for (copy, mac) in [
        (BOTH, "x=1\nexport A_TOKEN=\"<A>\" # work account, since 2026-12-24T10:00:00Z\ny=2\nb=<B>\n"),
        (BOTH, "x=1\nexport A_TOKEN=\"<A>\" # ubuntu24.04 sha256sum v1alpha1\ny=2\nb=<B>\n"),
        (BOTH, "x=1\nexport A_TOKEN=\"<A>\"; export HOST_NAME=registry2.eu-west-1.example.com\ny=2\nb=<B>\n"),
        (BOTH, "x=1\nRENAMED_TOKEN2=<A>\ny=2\nb=<B>\nalias ll='ls -l'\napi=client.k8s.io/v1beta1\n"),
        (BOTH, "x=1\nexport A_TOKEN=\"<A>\" # work\ny=2\nb=<B>\ncommit=<N>\n"),
        (BOTH, "x=1\nold=<A>\ny=2\nb=<B>\nc=$(op read \"op://v/<N>/f\")\n"),
        (
            "x=<N>\nexport A_TOKEN=\"{{secret op://v/i/a}}\"\nb={{secret op://v/i/b}}\n",
            "old=<A>\nb=<B>\ny=<N> # moved\n",
        ),
    ] {
        let copy = copy.replace("<N>", NEW_ONE);
        let sys = edited_copy(&copy, &mac.replace("<N>", NEW_ONE));
        assert_eq!(captured(&sys), 0, "{mac}");
        assert_ne!(repo_text(&sys), copy);
    }
}

#[test]
fn a_variable_or_a_command_in_the_place_of_a_reference_is_an_edit() {
    quiet();
    for text in ["${A_TOKEN}", "$(op read op://v/i/a)", "$(security -w (x))"] {
        edited_place_stays(text);
    }
}

#[test]
fn refresh_leaves_every_spelling_of_a_variable_or_a_command() {
    quiet();
    for (text, stays) in [
        ("$token", true),
        ("\\$A_TOKEN", true),
        ("\\\"$token\\\"", true),
        ("$argv[1]", true),
        ("(op read op://v/i/a)", true),
        ("`security -w (x)`", true),
        ("$kX9vQ2mL7pR4tB8n", false),
        ("another-value-9", false),
    ] {
        let copy = "a={{secret op://v/i/a}}\nb={{secret op://v/i/b}}\n";
        let sys = work_file("");
        sys.add_file(Path::new(REPO), copy.as_bytes());
        assert_eq!(applied(&sys), 0);
        let filled = mac_text(&sys);
        let mac = filled.replace("alpha-value-1111", text);
        sys.add_file(Path::new(MAC), mac.as_bytes());
        assert_eq!(refreshed(&sys, &[]).unwrap(), i32::from(stays), "{text}");
        assert_eq!(mac_text(&sys), if stays { mac } else { filled }, "{text}");
    }
}

fn edited_place_stays(text: &str) {
    let copy = "a={{secret op://v/i/a}}\nx=1\nb={{secret op://v/i/b}}\n";
    let sys = work_file("");
    sys.add_file(Path::new(REPO), copy.as_bytes());
    assert_eq!(applied(&sys), 0);
    let mac = mac_text(&sys).replace("alpha-value-1111", text);
    sys.add_file(Path::new(MAC), mac.as_bytes());
    assert_eq!(status(&sys), Status::Capture, "{text}");
    assert_eq!(refreshed(&sys, &[]).unwrap(), 1);
    assert!(mac_text(&sys).contains(&format!("a={text}\n")));
    assert_eq!(repo_text(&sys), copy);
    let lines = differences(copy.as_bytes(), mac_text(&sys).as_bytes());
    assert!(matches!(lines, Difference::Lines(_)));
    assert_eq!(added(&sys, &[], Some("here")).unwrap(), 0);
    let own = sys.file_text(Path::new(OWN_COPY)).unwrap();
    assert_eq!(own, copy.replace("{{secret op://v/i/a}}", text));
    assert_eq!(status(&sys), Status::InSync);
}

#[test]
fn a_value_that_looks_like_a_variable_is_still_a_value() {
    quiet();
    let sys = mac_with(COPY, None);
    sys.set_output(OP, 0, "$NPMVALUE");
    assert_eq!(applied(&sys), 0);
    assert_eq!(status(&sys), Status::InSync);
    assert_eq!(refreshed(&sys, &[]).unwrap(), 0);
}

#[test]
fn a_file_whose_token_is_now_a_variable_can_be_stored_plain() {
    quiet();
    for text in ["${NPM_TOKEN}", "\"$(op read \"op://Private/npm/token\")\""] {
        stored_plain_with(text);
    }
}

fn stored_plain_with(text: &str) {
    for noted_earlier in [false, true] {
        let sys = mac_with(COPY, None);
        assert_eq!(applied(&sys), 0);
        committed(&sys, &COPIES);
        let mac = FILLED.replace(VALUE, text);
        sys.add_file(Path::new(MAC), mac.as_bytes());
        assert_eq!(status(&sys), Status::Capture);
        let why = format!("{:#}", added(&sys, &[], Some("here")).unwrap_err());
        assert!(why.contains("--plain --to here"), "{why}");
        if noted_earlier {
            let (ctx, _) = load(&sys);
            let reference = Reference::parse("op://Private/npm/token").unwrap();
            let copy = sha256(COPY.as_bytes());
            let mut seen = seen::Seen::open(&ctx);
            let places = [(&reference, text)];
            seen.noticed(".npmrc", (&copy, mac.as_bytes()), &places);
            assert_eq!(status(&sys), Status::Capture);
        }
        sys.add_file(Path::new("/repo/heimr.toml"), b"[machine.Air]\n");
        assert_eq!(added_plain(&sys).unwrap(), 0);
        assert_eq!(repo_text(&sys), mac);
        assert_eq!(status(&sys), Status::InSync);
        let line = format!("export NPM_TOKEN={VALUE}\n");
        sys.add_file(Path::new(ZSHRC), line.as_bytes());
        let why = add_of(&sys, "~/.zshrc", FileOptions::default()).unwrap_err();
        assert!(format!("{why:#}").contains("holds a value"), "{why:#}");
    }
}

#[test]
fn capture_names_plain_only_when_no_unknown_text_took_the_place() {
    if child() {
        heimr::ui::init(heimr::ui::Choice::Never, Default::default());
        for text in ["${NPM_TOKEN}", "unknown-1\nx=1"] {
            let mac = FILLED.replace(VALUE, text);
            let sys = mac_with(COPY, Some(&mac));
            assert_eq!(captured(&sys), 1);
        }
        return;
    }
    let out = printed!("capture_names_plain_only_when_no_unknown_text_took_the_place");
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let way =
        "remove .npmrc from files.secrets in heimr.toml, then `heimr files add ~/.npmrc --plain`";
    assert_eq!(out.matches(way).count(), 1, "{out}");
    assert_eq!(out.matches("is not in the file").count(), 1, "{out}");
}

#[test]
fn giving_up_an_own_copy_takes_its_entry_off_the_list() {
    quiet();
    let shared = "[machine.Air]\n\n[files]\nsecrets = [\".npmrc\"]\n";
    let own = |entry: &str, before: &str| {
        format!("{before}[machine.Air]\n\n[machine.Air.files]\nsecrets = [\"{entry}\"]\n")
    };
    let above = "[files]\nsecrets = [\".npmrc\"]\n\n";
    for (config, mine, theirs, listed) in [
        (own("-.npmrc", above), "color=true\n", COPY, true),
        (own(".npmrc", ""), COPY, "color=true\n", false),
        (own(".npmrc", ""), COPY, COPY, true),
        (shared.to_string(), "color=true\n", COPY, true),
    ] {
        let sys = mac_with(theirs, None);
        sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
        sys.add_file(Path::new(OWN_COPY), mine.as_bytes());
        let (ctx, mut state) = load(&sys);
        heimr::edit::files_remove(&ctx, &mut state, "~/.npmrc", Some("here")).unwrap();
        let (ctx, _) = load(&sys);
        let now = ctx.desired.files_secrets.iter().any(|f| f == ".npmrc");
        assert_eq!(now, listed, "{config}");
        assert_eq!(applied(&sys), 0, "{config}");
        assert_eq!(
            mac_text(&sys),
            if listed { FILLED } else { theirs },
            "{config}"
        );
    }
}

#[test]
fn a_profile_no_mac_uses_gets_no_note_about_its_references() {
    let copy = "/repo/files/profiles/work/.workrc";
    let config = "[machine.Air]\n\n[profile.work.files]\nsecrets = [\".workrc\"]\n";
    let sys = mac_with(COPY, None);
    sys.add_file(Path::new("/repo/files/home/.plain"), COPY.as_bytes());
    sys.add_file(Path::new(copy), COPY.as_bytes());
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let (ctx, _) = load(&sys);
    let notes = heimr::commands::config_notes(&ctx).join("\n");
    assert!(notes.contains("files/home/.plain holds"), "{notes}");
    assert!(!notes.contains(".workrc"), "{notes}");
}

#[test]
fn a_token_beside_the_references_is_named_with_its_line() {
    let copy = format!("{COPY}aws_access_key_id = AKIA{}\n", "A1".repeat(8));
    let (problems, _) = problems_with(LISTED, &copy);
    let line = COPY.lines().count() + 1;
    let said = format!("an AWS token in line {line}, which needs a reference too");
    assert!(problems.contains(&said), "{problems}");
}

#[test]
fn a_value_in_a_name_or_in_data_of_a_setting_is_found_too() {
    quiet();
    let sys = mac_with(KEYED, None);
    assert_eq!(applied(&sys), 0);
    let (ctx, _) = load(&sys);
    let mut named = plist::Dictionary::new();
    named.insert(VALUE.into(), true.into());
    for setting in [
        plist::Value::Dictionary(named),
        plist::Value::Data(format!("login {VALUE}").into_bytes()),
    ] {
        let found = secrets::in_setting(&ctx, &setting, None);
        assert_eq!(found, ["op://Private/npm/token"], "{setting:?}");
    }
}

#[test]
fn files_add_stops_when_this_mac_takes_the_file_off_the_list() {
    quiet();
    let config = "[machine.Air.files]\nsecrets = [\"-.npmrc\"]\n";
    let sys = mac_with(COPY, Some(FILLED));
    sys.remove(Path::new(REPO)).unwrap();
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    let given = ["op://Private/npm/token"];
    let why = format!("{:#}", added(&sys, &given, Some("shared")).unwrap_err());
    assert!(why.contains("from files.secrets"), "{why}");
    assert_eq!(text(&sys), config);
    assert!(sys.file(Path::new(REPO)).is_none());
}

#[test]
fn a_reference_that_is_no_secret_excuses_no_longer_one() {
    quiet();
    let sys = copied_value();
    let config = format!("{LISTED}not_secret = [\"op://Private/npm/tok\"]\n");
    sys.add_file(Path::new("/repo/heimr.toml"), config.as_bytes());
    assert!(add_of(&sys, "~/.zshrc", FileOptions::default()).is_err());
    assert_eq!(capture_all(&sys), 1);
    nothing_leaked(&sys, VALUE);
}

#[test]
fn plain_finds_a_value_without_a_person_too() {
    quiet();
    let sys = off_the_list("color=true\n");
    let (mut ctx, mut state) = load(&sys);
    ctx.interactive = false;
    let options = FileOptions::default().plain(true);
    let done = edit::files_add(&ctx, &mut state, "~/.npmrc", options, None);
    let why = format!("{:#}", done.unwrap_err());
    let said = "still has a value of op://Private/npm/token";
    assert!(why.contains(said), "{why}");
    nothing_leaked(&sys, VALUE);
}

#[test]
fn a_reference_stays_when_its_vault_is_shut_while_another_one_is_added() {
    quiet();
    let sys = two_values();
    sys.remove(Path::new(STORE)).unwrap();
    let mac = format!("{}third=charlie-value-3333\n", mac_text(&sys));
    sys.add_file(Path::new(MAC), mac.as_bytes());
    sys.set_output_full(READ_A, 1, "", "[ERROR] session expired");
    sys.set_output(&format!("{SECURITY} -w"), 0, "charlie-value-3333\n");
    let given = ["keychain://my%20service/me"];
    let why = format!("{:#}", added(&sys, &given, None).unwrap_err());
    assert!(why.contains("op is not signed in"), "{why}");
    assert_eq!(repo_text(&sys), TWO);
}
