use crate::areas::packages::not_installed;
use crate::ctx::Ctx;
use crate::secrets::question::Text;
use crate::secrets::template::{Kind, Reference, LINE_ENDS, OPEN};
use crate::system::{Output, System};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub const SECURITY: &str = "/usr/bin/security";
const PATIENCE: u64 = 120;
const LONGEST_VALUE: usize = 64 * 1024;
const NOT_FOUND: i32 = 44;
const KEPT_SHUT: [i32; 3] = [36, 51, 128];

pub struct Value(String);

impl Value {
    pub fn text(&self) -> &str {
        &self.0
    }
}

enum Refused {
    Gone(String),
    One(String),
    All(String),
}

type Answer = Result<Arc<Value>, String>;

#[derive(Default)]
pub struct Known {
    answers: BTreeMap<String, Answer>,
    shut: Vec<(Kind, String)>,
    gone: BTreeSet<String>,
    pub(super) text: Text,
}

impl Known {
    fn answer(&self, r: &Reference) -> Option<Answer> {
        let shut = || self.shut.iter().find(|(kind, _)| *kind == r.kind);
        match self.answers.get(r.text()) {
            Some(known) => Some(known.clone()),
            None => shut().map(|(_, why)| Err(why.clone())),
        }
    }
}

pub fn read(ctx: &Ctx, r: &Reference) -> Answer {
    let known = || ctx.secrets.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(answer) = known().answer(r) {
        return answer;
    }
    let waiting = crate::ui::Spinner::start(&format!("waiting for {}", owner(r.kind)));
    let asked = match r.kind {
        Kind::OnePassword => one_password(ctx.sys, r),
        Kind::Keychain => keychain(ctx.sys, r),
    };
    drop(waiting);
    let answer = match asked {
        Ok(bytes) => usable(r, bytes).map(|text| Arc::new(Value(text))),
        Err(Refused::One(why)) => Err(why),
        Err(Refused::Gone(why)) => {
            known().gone.insert(r.text().to_string());
            Err(why)
        }
        Err(Refused::All(why)) => {
            known().shut.push((r.kind, why.clone()));
            Err(why)
        }
    };
    known().answers.insert(r.text().to_string(), answer.clone());
    answer
}

pub fn gone(ctx: &Ctx, r: &Reference) -> bool {
    let known = ctx.secrets.lock().unwrap_or_else(|e| e.into_inner());
    known.gone.contains(r.text())
}

fn owner(kind: Kind) -> &'static str {
    match kind {
        Kind::OnePassword => "1Password",
        Kind::Keychain => "the keychain",
    }
}

fn usable(r: &Reference, bytes: Vec<u8>) -> Result<String, String> {
    if bytes.len() > LONGEST_VALUE {
        return Err(format!("the value of {r} is longer than 64 KiB"));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("the value of {r} is not text"))?;
    if text.trim().is_empty() {
        return Err(format!("the value of {r} is empty"));
    }
    if text.contains(LINE_ENDS) {
        return Err(format!(
            "the value of {r} has a line break, and a reference stands for text on a single line"
        ));
    }
    if text.contains('\0') || text.contains(OPEN) {
        return Err(format!(
            "the value of {r} holds characters heimr cannot write"
        ));
    }
    Ok(text)
}

fn silent(kind: Kind, r: &Reference, e: &anyhow::Error) -> Refused {
    if not_installed(e) {
        return Refused::All(match kind {
            Kind::OnePassword => format!(
                "{r} needs op, the command line tool of 1Password, and it is not installed; `brew install --cask 1password-cli` installs it"
            ),
            Kind::Keychain => format!("{SECURITY} is missing, so {r} cannot be read"),
        });
    }
    let window = match kind {
        Kind::OnePassword => "",
        Kind::Keychain => {
            "; macOS may still show a window for it; deny it there and run the command again"
        }
    };
    Refused::All(format!(
        "{} gave no answer for {r} within {PATIENCE} seconds{window}",
        owner(kind)
    ))
}

fn says_itself(said: &str, word: &str, r: &Reference) -> bool {
    let names = r.parts.iter().map(|part| part.to_lowercase());
    let names: Vec<String> = names.filter(|name| name.contains(word)).collect();
    let named = names.iter().flat_map(|name| {
        let found = said.match_indices(name.as_str());
        found.map(|(at, name)| at..at + name.len())
    });
    let named: Vec<std::ops::Range<usize>> = named.collect();
    let mut found = said.match_indices(word);
    found.any(|(at, _)| !named.iter().any(|name| name.contains(&at)))
}

fn one_password(sys: &dyn System, r: &Reference) -> Result<Vec<u8>, Refused> {
    let args = ["read", "--no-newline", r.text()];
    let out = sys
        .run_timeout("op", &args, PATIENCE)
        .map_err(|e| silent(r.kind, r, &e))?;
    if out.ok() {
        return Ok(out.stdout);
    }
    let said = out.stderr.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| says_itself(&said, w, r));
    if says(&[
        "sign in",
        "signed in",
        "signin",
        "sign-in",
        "session",
        "authoriz",
        "locked",
        "desktop app",
        "no account",
    ]) {
        return Err(Refused::All(format!(
            "1Password did not give out {r}, because op is not signed in; unlock 1Password and switch on its command-line integration, or run `op signin`"
        )));
    }
    let unknown = format!(
        "1Password knows no single value for {r}; check the names of the vault, the item and the field"
    );
    if says(&["more than one"]) {
        return Err(Refused::One(unknown));
    }
    if says(&[
        "isn't a",
        "isn't an",
        "could not find",
        "not found",
        "does not have",
    ]) {
        return Err(Refused::Gone(unknown));
    }
    Err(Refused::One(format!(
        "op ended with code {} and gave no value for {r}; `op whoami` shows whether a user is signed in",
        out.code
    )))
}

fn keychain(sys: &dyn System, r: &Reference) -> Result<Vec<u8>, Refused> {
    let ask = |how: &str| {
        let (service, account) = (r.parts[0].as_str(), r.parts[1].as_str());
        let args = ["find-generic-password", "-s", service, "-a", account, how];
        sys.run_timeout(SECURITY, &args, PATIENCE)
            .map_err(|e| silent(r.kind, r, &e))
    };
    let mut out = ask("-w")?;
    if !out.ok() {
        return Err(keychain_refusal(r, &out));
    }
    if out.stdout.last() == Some(&b'\n') {
        out.stdout.pop();
    }
    match maybe_hex(&out.stdout) {
        None => Ok(out.stdout),
        Some(bytes) => match ask("-g")? {
            told if !told.ok() => Err(keychain_refusal(r, &told)),
            told if shows_hex(&told) => Ok(bytes),
            _ => Ok(out.stdout),
        },
    }
}

fn keychain_refusal(r: &Reference, out: &Output) -> Refused {
    let (service, account) = (&r.parts[0], &r.parts[1]);
    match out.code {
        NOT_FOUND => Refused::Gone(format!(
            "the keychain holds no password for the service {service:?} and the account {account:?}"
        )),
        code if KEPT_SHUT.contains(&code) => Refused::All(format!(
            "the keychain did not give out {r}; it is locked, or the question of macOS was declined"
        )),
        code => Refused::One(format!(
            "security ended with code {code} and gave no value for {r}"
        )),
    }
}

fn maybe_hex(shown: &[u8]) -> Option<Vec<u8>> {
    let digits = |b: &u8| b.is_ascii_digit() || (b'a'..=b'f').contains(b);
    if shown.is_empty() || !shown.len().is_multiple_of(2) || !shown.iter().all(digits) {
        return None;
    }
    let bytes: Vec<u8> = shown
        .chunks(2)
        .filter_map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
        .collect();
    let printable = |b: &u8| (0x20..0x7f).contains(b);
    (!bytes.iter().all(printable)).then_some(bytes)
}

fn shows_hex(out: &Output) -> bool {
    out.stderr
        .lines()
        .any(|l| l.trim_start().starts_with("password: 0x"))
}
