use crate::areas::packages::compare as packages_compare;
use crate::ctx::Ctx;
use crate::output::shell_quote;
use anyhow::{Context, Result};
use std::path::PathBuf;

pub const COPIED: &str = ".local/bin/heimr";
pub const MARKER: &str = ".local/bin/.heimr-copied";

const MAC: &str = "Darwin";

const COPIED_FROM: &str = "copied by heimr fleet from ";

pub fn own_arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    }
}

pub fn own_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn own_binary(ctx: &Ctx) -> Result<Vec<u8>> {
    let exe = std::env::current_exe().context("cannot find the heimr that runs here")?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    ctx.sys
        .read(&exe)?
        .with_context(|| format!("cannot read {}", exe.display()))
}

pub fn probe() -> String {
    let script = format!("uname -sm; if [ -f \"$HOME/{MARKER}\" ]; then cat \"$HOME/{MARKER}\"; \"$HOME/{COPIED}\" --version 2>/dev/null || echo heimr none; fi");
    format!("/bin/sh -c {}", shell_quote(&script))
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Probe {
    pub system: String,
    pub arch: String,
    pub copied: Option<String>,
    pub version: Option<String>,
}

pub fn parse_probe(text: &str) -> Probe {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or_default();
    let (system, arch) = first.split_once(' ').unwrap_or(("", first));
    let copied = lines.next().map(str::to_string);
    let version = lines
        .next()
        .map(|l| l.strip_prefix("heimr ").unwrap_or(l).trim())
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()))
        .map(str::to_string);
    Probe {
        system: system.to_string(),
        arch: arch.to_string(),
        copied,
        version,
    }
}

impl Probe {
    pub fn fits(&self) -> bool {
        self.system == MAC && self.arch == own_arch()
    }

    pub fn other_system(&self) -> Option<&str> {
        Some(self.system.as_str()).filter(|s| !s.is_empty() && *s != MAC)
    }

    pub fn behind(&self) -> bool {
        self.copied.is_some()
            && self.version.as_deref().is_none_or(|v| {
                packages_compare(v, own_version()) == Some(std::cmp::Ordering::Less)
            })
    }
}

pub fn copy_command(from: &str) -> String {
    let script = format!(
        "set -e; f=\"$HOME/{COPIED}\"; mkdir -p \"$(dirname \"$f\")\"; read -r n; head -c \"$n\" > \"$f.new\"; if [ \"$(wc -c < \"$f.new\" | tr -d ' ')\" != \"$n\" ]; then rm -f \"$f.new\"; echo \"the copy of heimr arrived incomplete, the one there stays as it is\" >&2; exit 1; fi; chmod 755 \"$f.new\"; mv -f \"$f.new\" \"$f\"; printf '%s\\n' {} > \"$HOME/{MARKER}\"; \"$f\" --version",
        shell_quote(&format!("{COPIED_FROM}{from}"))
    );
    format!("sh -c {}", shell_quote(&script))
}

pub fn framed(binary: &[u8]) -> Vec<u8> {
    let mut out = format!("{}\n", binary.len()).into_bytes();
    out.extend_from_slice(binary);
    out
}

pub fn copied_from(ctx: &Ctx) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let exe = std::fs::canonicalize(&exe).unwrap_or(exe);
    let home: PathBuf = ctx.home.join(COPIED);
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    if exe != home {
        return None;
    }
    let text = ctx.sys.read(&ctx.home.join(MARKER)).ok()??;
    let line = String::from_utf8_lossy(&text).trim().to_string();
    Some(line.strip_prefix(COPIED_FROM).unwrap_or(&line).to_string())
}
