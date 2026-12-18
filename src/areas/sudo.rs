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
const LINE: &str = "auth       sufficient     pam_tid.so";

fn is_tid_line(l: &str) -> bool {
    let mut it = l.split_whitespace();
    it.next() == Some("auth") && it.next() == Some("sufficient") && it.next() == Some("pam_tid.so")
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
    for l in source.lines() {
        let trimmed = l.trim_start();
        if !done && trimmed.starts_with('#') && is_tid_line(trimmed.trim_start_matches('#')) {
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
        crate::ui::note("if macOS asks whether this terminal may administer your computer, allow it; heimr waits for the answer");
        let (step, answer) = write_as_root(ctx, &new)?;
        if answer.ok() {
            check_written(ctx, &new)?;
            done.keys.push(sel[0].key());
        } else {
            done.notes.push(failure_note(step, &answer));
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
                "sudo: nothing to capture; set [sudo] touch_id = false to stop managing it".into(),
            );
        }
        Ok(done)
    }
}

fn wanted_text(ctx: &Ctx) -> Result<String> {
    let source = match ctx.sys.read(Path::new(SUDO_LOCAL))? {
        Some(b) => String::from_utf8_lossy(&b).into_owned(),
        None => ctx
            .sys
            .read(Path::new(TEMPLATE))?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default(),
    };
    Ok(with_touch_id(&source))
}

fn write_as_root(ctx: &Ctx, new: &str) -> Result<(&'static str, Output)> {
    let mut answer = ctx.sys.run_input(
        crate::runner::SUDO,
        &["-n", "/usr/bin/tee", SUDO_LOCAL],
        new.as_bytes(),
    )?;
    let mut step = "writing";
    for (what, args) in [
        (
            "setting the owner of",
            ["-n", "/usr/sbin/chown", "root:wheel", SUDO_LOCAL],
        ),
        (
            "setting the mode of",
            ["-n", "/bin/chmod", "644", SUDO_LOCAL],
        ),
    ] {
        if answer.ok() {
            step = what;
            answer = ctx.sys.run(crate::runner::SUDO, &args)?;
        }
    }
    Ok((step, answer))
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

fn failure_note(step: &str, answer: &Output) -> String {
    format!(
        "{step} {SUDO_LOCAL} failed (exit {}): {}",
        answer.code,
        answer
            .stderr
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("no reason given")
    )
}
