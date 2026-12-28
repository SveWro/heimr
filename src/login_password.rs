use crate::launchd;
use crate::runner::SUDO;
use crate::system::System;
use std::path::Path;

const STORED: &str = "/etc/kcpassword";
const MASK: [u8; 11] = [
    0x7D, 0x89, 0x52, 0x23, 0xD2, 0xBC, 0xDD, 0xEA, 0xA3, 0xB9, 0x1F,
];
const WAIT: u64 = 20;
const AT_THE_SCREEN: &str = "Aqua";
const SCRIPT: &str = r#"ObjC.import('OpenDirectory');
const LOCAL_AND_JOINED = 0x2201;
const INVALID = 5000;
function run() {
  const session = $.ODSession.defaultSession;
  const node = $.ODNode.nodeWithSessionTypeError(session, LOCAL_AND_JOINED, null);
  if (node.isNil()) return 'unknown';
  const user = node.recordWithRecordTypeNameAttributesError('dsRecTypeStandard:Users', typed[0], $(), null);
  if (user.isNil()) return 'unknown';
  const error = $();
  if (user.verifyPasswordError(typed[1], error)) return 'right';
  return Number(error.code) === INVALID ? 'wrong' : 'unknown';
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Right,
    Wrong,
    Unknown,
    NotStored,
    Untouched,
}

pub fn unmask(stored: &[u8]) -> Option<String> {
    let plain = stored.iter().zip(MASK.iter().cycle()).map(|(a, b)| a ^ b);
    String::from_utf8(plain.take_while(|b| *b != 0).collect()).ok()
}

pub fn script(user: &str, password: &str) -> String {
    let typed = serde_json::json!([user, password]);
    format!("const typed = {typed};\n{SCRIPT}")
}

pub fn is_refused_here(sys: &dyn System) -> bool {
    let session = launchd::ask(sys, &["managername"]).ok();
    let name = session.filter(|o| o.ok()).map(|o| o.stdout_str());
    name.is_some_and(|name| !name.trim().is_empty() && name.trim() != AT_THE_SCREEN)
}

fn stored(sys: &dyn System) -> Option<Vec<u8>> {
    let stored = sys.run(SUDO, &["-n", "/bin/cat", STORED]).ok()?;
    (stored.ok() && !stored.stdout.is_empty()).then_some(stored.stdout)
}

pub struct Held {
    there: bool,
    bytes: Option<Vec<u8>>,
}

pub fn held(sys: &dyn System) -> Held {
    Held {
        there: is_there(sys),
        bytes: stored(sys),
    }
}

pub fn is_there(sys: &dyn System) -> bool {
    sys.exists(Path::new(STORED))
}

pub fn judge(sys: &dyn System, user: &str, before: &Held) -> Verdict {
    if !is_there(sys) {
        return if before.there {
            Verdict::NotStored
        } else {
            Verdict::Untouched
        };
    }
    let Some(now) = stored(sys) else {
        return Verdict::Unknown;
    };
    let verdict = match unmask(&now) {
        Some(password) => ask(sys, user, &password),
        None => Verdict::Unknown,
    };
    let untouched = before.bytes.as_ref() == Some(&now);
    match verdict {
        Verdict::Wrong | Verdict::Unknown if untouched => Verdict::Untouched,
        verdict => verdict,
    }
}

fn ask(sys: &dyn System, user: &str, password: &str) -> Verdict {
    let asked = script(user, password);
    let args = ["-l", "JavaScript", "-"];
    let answer = sys.run_input_timeout("osascript", &args, asked.as_bytes(), WAIT);
    match answer.map(|o| o.stdout_str().trim().to_string()).as_deref() {
        Ok("right") => Verdict::Right,
        Ok("wrong") => Verdict::Wrong,
        _ => Verdict::Unknown,
    }
}
