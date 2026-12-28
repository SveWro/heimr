use crate::areas::{Area, AreaKind, Done};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Val};
use crate::system::Output;
use crate::tomlutil::Layer;
use anyhow::Result;
use std::path::Path;
use toml_edit::DocumentMut;

pub struct Sudo;

pub const SUDO_LOCAL: &str = "/etc/pam.d/sudo_local";
pub const TEMPLATE: &str = "/etc/pam.d/sudo_local.template";
const PAM_FOLDER: &str = "/etc/pam.d";
const LOCKS: [&str; 4] = ["uchg", "schg", "uappnd", "sappnd"];
const ADMINISTER: &str = "SystemPolicySysAdminFiles";
const LINE: &str = "auth       sufficient     pam_tid.so";

fn is_tid_line(l: &str) -> bool {
    let mut it = l.split_whitespace();
    it.next() == Some("auth") && it.next() == Some("sufficient") && it.next() == Some("pam_tid.so")
}

fn is_reattach_line(l: &str) -> bool {
    !l.trim_start().starts_with('#') && l.contains("pam_reattach.so")
}

pub fn reaches_tmux(text: &str) -> bool {
    text.lines()
        .take_while(|l| !is_tid_line(l))
        .any(is_reattach_line)
}

pub fn has_touch_id(text: &str) -> bool {
    text.lines().any(is_tid_line)
}

pub fn with_touch_id(source: &str) -> String {
    if has_touch_id(source) {
        return source.to_string();
    }
    let mut out = Vec::new();
    let mut done = false;
    let reattach = source
        .lines()
        .enumerate()
        .filter(|(_, l)| is_reattach_line(l))
        .last()
        .map(|(i, _)| i);
    for (i, l) in source.lines().enumerate() {
        let trimmed = l.trim_start();
        let in_order = reattach.is_none_or(|r| r < i);
        if !done
            && in_order
            && trimmed.starts_with('#')
            && is_tid_line(trimmed.trim_start_matches('#'))
        {
            out.push(LINE.to_string());
            done = true;
        } else {
            out.push(l.to_string());
        }
    }
    if !done {
        out.push(LINE.to_string());
    }
    let mut text = out.join("\n");
    text.push('\n');
    text
}

const MACOS_ASKS: &str = "if macOS asks whether this terminal may administer your computer, allow it; heimr waits for the answer; if you stop heimr before that and allow it later, macOS makes the change all the same";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    Nothing,
    Text(String),
    NoFile,
}

fn only_comments_of(template: &str, rest: &str) -> bool {
    let known: Vec<&str> = template.lines().map(str::trim).collect();
    let mut lines = rest.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.all(|l| l.starts_with('#') && known.contains(&l))
}

pub fn without_touch_id(text: &str, template: &str) -> Left {
    if !has_touch_id(text) {
        return Left::Nothing;
    }
    let kept: String = text
        .split_inclusive('\n')
        .filter(|l| !is_tid_line(l))
        .collect();
    if only_comments_of(template, &kept) {
        Left::NoFile
    } else {
        Left::Text(kept)
    }
}

fn text_of(ctx: &Ctx, path: &str) -> Result<Option<String>> {
    let bytes = ctx.sys.read(Path::new(path))?;
    Ok(bytes.map(|b| String::from_utf8_lossy(&b).into_owned()))
}

pub fn now(ctx: &Ctx) -> Result<Option<String>> {
    text_of(ctx, SUDO_LOCAL)
}

fn exact_text(ctx: &Ctx) -> Result<Option<String>> {
    let Some(bytes) = ctx.sys.read(Path::new(SUDO_LOCAL))? else {
        return Ok(None);
    };
    match String::from_utf8(bytes) {
        Ok(text) => Ok(Some(text)),
        Err(_) => anyhow::bail!("{SUDO_LOCAL} is not UTF-8, so heimr leaves it alone"),
    }
}

fn refuse_link(ctx: &Ctx) -> Result<()> {
    if ctx.sys.is_symlink(Path::new(SUDO_LOCAL)) {
        anyhow::bail!(
            "{SUDO_LOCAL} is a symbolic link, so another program manages it, and heimr changes nothing through it"
        );
    }
    Ok(())
}

pub fn without_heimr(ctx: &Ctx) -> Result<Left> {
    let Some(text) = exact_text(ctx)? else {
        return Ok(Left::Nothing);
    };
    let left = without_touch_id(&text, &text_of(ctx, TEMPLATE)?.unwrap_or_default());
    if left != Left::Nothing {
        refuse_link(ctx)?;
    }
    Ok(left)
}

pub fn take_out(ctx: &Ctx, left: &Left) -> Result<()> {
    if *left == Left::Nothing {
        return Ok(());
    }
    let rights = crate::runner::Rights::ask(
        ctx,
        "turning off Touch ID for sudo needs administrator rights",
    );
    if !rights.held() {
        anyhow::bail!("it needs administrator rights, and none were given");
    }
    if without_heimr(ctx)? != *left {
        anyhow::bail!("{SUDO_LOCAL} changed in the meantime, so heimr left it alone");
    }
    crate::ui::note(MACOS_ASKS);
    match left {
        Left::Text(rest) => write_as_root(ctx, rest)?,
        _ => {
            let args = ["-n", "/bin/rm", SUDO_LOCAL];
            let answer = ctx.sys.run(crate::runner::SUDO, &args)?;
            if !answer.ok() {
                anyhow::bail!("{}", failure_note(ctx, "removing", &answer));
            }
        }
    }
    match left {
        Left::Text(rest) => check_written(ctx, rest),
        _ if ctx.sys.exists(Path::new(SUDO_LOCAL)) => {
            anyhow::bail!("{SUDO_LOCAL} is still there")
        }
        _ => Ok(()),
    }
}

impl Area for Sudo {
    fn kind(&self) -> AreaKind {
        AreaKind::Sudo
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        if !ctx.desired.sudo_touch_id {
            return Ok(vec![]);
        }
        let text = ctx
            .sys
            .read(Path::new(SUDO_LOCAL))?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        Ok(vec![Entry {
            id: EntryId::TouchId,
            label: "Touch ID for sudo".into(),
            display: None,
            repo: Some(Val::Present),
            mac: if has_touch_id(&text) {
                Some(Val::Present)
            } else {
                None
            },
            needs_root: true,
            note: None,
            unreadable: None,
            versions: None,
        }])
    }

    fn describe(&self, _ctx: &Ctx, _e: &Entry) -> String {
        format!("write {SUDO_LOCAL} through /usr/bin/sudo tee, owned by root:wheel, mode 644  (adds pam_tid.so)")
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        if sel.is_empty() {
            return Ok(done);
        }
        if !ctx.terminal {
            done.notes.push(
                "Touch ID for sudo needs root; run `heimr apply sudo touch_id` in a terminal"
                    .into(),
            );
            return Ok(done);
        }
        let new = wanted_text(ctx)?;
        let rights = crate::runner::Rights::ask(
            ctx,
            "turning on Touch ID for sudo needs administrator rights",
        );
        if !rights.held() {
            done.notes
                .push("Touch ID for sudo needs administrator rights, and none were given".into());
            return Ok(done);
        }
        crate::ui::note(&format!("{MACOS_ASKS}, and `heimr sudo off` takes it back"));
        match write_as_root(ctx, &new) {
            Ok(()) => {
                check_written(ctx, &new)?;
                done.keys.push(sel[0].key());
            }
            Err(why) => done.notes.push(format!("{why:#}")),
        }
        Ok(done)
    }

    fn destination(
        &self,
        _ctx: &Ctx,
        _doc: &DocumentMut,
        _e: &Entry,
        _to: Option<&Layer>,
    ) -> Option<Layer> {
        None
    }

    fn capture(
        &self,
        _ctx: &Ctx,
        _doc: &mut DocumentMut,
        sel: &[&Entry],
        _to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        if !sel.is_empty() {
            done.notes.push(
                "sudo: nothing to capture; heimr sudo off turns Touch ID off here and in the repo"
                    .into(),
            );
        }
        Ok(done)
    }
}

pub fn wanted_text(ctx: &Ctx) -> Result<String> {
    refuse_link(ctx)?;
    let source = match exact_text(ctx)? {
        Some(text) => text,
        None => text_of(ctx, TEMPLATE)?.unwrap_or_default(),
    };
    Ok(with_touch_id(&source))
}

fn write_as_root(ctx: &Ctx, new: &str) -> Result<()> {
    let before = now(ctx).ok().flatten();
    let args = ["-n", "/usr/bin/tee", SUDO_LOCAL];
    let answer = ctx
        .sys
        .run_input(crate::runner::SUDO, &args, new.as_bytes())?;
    if !answer.ok() {
        let mut why = failure_note(ctx, "writing", &answer);
        if now(ctx).ok().flatten() != before {
            why.push_str("; the file changed all the same, so look at it before you rely on sudo");
        }
        anyhow::bail!("{why}");
    }
    let owner = ["-n", "/usr/sbin/chown", "root:wheel", SUDO_LOCAL];
    let mode = ["-n", "/bin/chmod", "644", SUDO_LOCAL];
    let set_owner = format!("`sudo chown root:wheel {SUDO_LOCAL}`");
    let set_mode = format!("`sudo chmod 644 {SUDO_LOCAL}`");
    for (step, args, missing) in [
        (
            "setting the owner of",
            owner,
            format!("its owner and mode are missing; {set_owner} and {set_mode} set them"),
        ),
        (
            "setting the mode of",
            mode,
            format!("its mode is missing; {set_mode} sets it"),
        ),
    ] {
        let answer = ctx.sys.run(crate::runner::SUDO, &args)?;
        if !answer.ok() {
            let mut why = failure_note(ctx, step, &answer);
            if now(ctx).ok().flatten().as_deref() == Some(new) {
                why.push_str(&format!(
                    "; the new text is in the file, and only {missing}"
                ));
            }
            anyhow::bail!("{why}");
        }
    }
    Ok(())
}

fn check_written(ctx: &Ctx, new: &str) -> Result<()> {
    let written = ctx
        .sys
        .read(Path::new(SUDO_LOCAL))?
        .map(|b| String::from_utf8_lossy(&b).into_owned());
    if written.as_deref() != Some(new) {
        anyhow::bail!(
            "{SUDO_LOCAL} does not hold what heimr wrote; look at it before you rely on sudo"
        );
    }
    Ok(())
}

fn ask_again(ctx: &Ctx) -> String {
    let id = ctx.sys.env_var("__CFBundleIdentifier").unwrap_or_default();
    let usual = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
    let plain = !id.is_empty() && !id.starts_with('-') && id.chars().all(usual);
    if plain {
        return format!("`tccutil reset {ADMINISTER} {id}` makes it ask again");
    }
    format!("`tccutil reset {ADMINISTER}` makes it ask again, for every app")
}

fn lock_on(ctx: &Ctx, path: &str) -> Option<String> {
    let args = ["-f", "%Sf", path];
    let answer = ctx.sys.run("/usr/bin/stat", &args).ok()?;
    let flags = answer.stdout_str();
    let locks = flags.trim().split(',').filter(|f| LOCKS.contains(f));
    let locks: Vec<&str> = locks.collect();
    if !answer.ok() || locks.is_empty() {
        return None;
    }
    Some(format!(
        "{path} is locked ({}); `sudo chflags no{} {path}` unlocks it",
        locks.join(", "),
        locks.join(",no")
    ))
}

fn failure_note(ctx: &Ctx, step: &str, answer: &Output) -> String {
    let refused = |line: &&str| line.contains("Operation not permitted");
    let lines = || answer.stderr.lines().map(str::trim);
    let refusal = lines().find(refused);
    if refusal.is_some() {
        let lock = [SUDO_LOCAL, PAM_FOLDER]
            .into_iter()
            .find_map(|path| lock_on(ctx, path));
        if let Some(lock) = lock {
            return format!("{step} {SUDO_LOCAL} failed, because {lock}");
        }
    }
    let said = refusal.or_else(|| lines().find(|l| !l.is_empty()));
    let mut note = format!(
        "{step} {SUDO_LOCAL} failed (exit {}): {}",
        answer.code,
        said.unwrap_or("no reason given")
    );
    if refusal.is_some() {
        note.push_str(&format!(
            "; macOS may have been told not to let this terminal administer the computer, and then it does not ask again, but {}",
            ask_again(ctx)
        ));
    }
    note
}
