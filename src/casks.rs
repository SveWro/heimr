use crate::areas::files::sha256;
use crate::areas::packages::{add_package, PackageKind};
use crate::ctx::{Ctx, CONFIG_FILE};
use crate::state::State;
use crate::ui;
use anyhow::{anyhow, bail, Result};
use std::path::PathBuf;
use toml_edit::Value;

pub const DIR: &str = "Casks";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaskFile {
    pub token: String,
    pub version: Option<String>,
    pub sha256: Option<String>,
    pub url: Option<String>,
    pub apps: Vec<String>,
    pub file: String,
}

pub(crate) fn quoted_after(line: &str, key: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix(key)?.trim_start();
    if let Some(sym) = rest.strip_prefix(':') {
        return Some(format!(
            ":{}",
            sym.split(|c: char| !c.is_alphanumeric() && c != '_')
                .next()
                .unwrap_or("")
        ));
    }
    let rest = rest.strip_prefix('"')?;
    Some(rest.split('"').next().unwrap_or("").to_string())
}

pub fn parse_cask(text: &str) -> CaskFile {
    let mut c = CaskFile::default();
    for line in text.lines() {
        let l = line.trim_start();
        if c.token.is_empty() && l.starts_with("cask \"") {
            c.token = quoted_after(l, "cask").unwrap_or_default();
        } else if c.version.is_none() && l.starts_with("version ") {
            c.version = quoted_after(l, "version");
        } else if c.sha256.is_none() && l.starts_with("sha256 ") {
            c.sha256 = quoted_after(l, "sha256");
        } else if c.url.is_none() && l.starts_with("url ") {
            c.url = quoted_after(l, "url");
        }
    }
    c.apps = crate::bundles::from_cask_file(text);
    c
}

pub fn major(version: &str) -> String {
    version
        .split(['.', ',', '-'])
        .next()
        .unwrap_or(version)
        .to_string()
}

pub fn unnumbered(name: &str) -> &str {
    match name.rsplit_once('@') {
        Some((base, tail)) if tail.starts_with(|c: char| c.is_ascii_digit()) => base,
        _ => name,
    }
}

pub fn interpolate(url: &str, version: &str) -> Result<String> {
    let (before, after) = match version.split_once(',') {
        Some((b, a)) => (b.to_string(), a.to_string()),
        None => (version.to_string(), String::new()),
    };
    let parts: Vec<&str> = before.split('.').collect();
    let mut out = url.to_string();
    for (pat, val) in [
        (
            "#{version.major_minor_patch}",
            parts.iter().take(3).cloned().collect::<Vec<_>>().join("."),
        ),
        (
            "#{version.major_minor}",
            parts.iter().take(2).cloned().collect::<Vec<_>>().join("."),
        ),
        (
            "#{version.major}",
            parts.first().cloned().unwrap_or("").to_string(),
        ),
        (
            "#{version.minor}",
            parts.get(1).cloned().unwrap_or("").to_string(),
        ),
        (
            "#{version.patch}",
            parts.get(2).cloned().unwrap_or("").to_string(),
        ),
        ("#{version.before_comma}", before.clone()),
        ("#{version.csv.first}", before.clone()),
        ("#{version.after_comma}", after.clone()),
        ("#{version.csv.second}", after.clone()),
        ("#{version.no_dots}", version.replace('.', "")),
        ("#{version.dots_to_underscores}", version.replace('.', "_")),
        ("#{version.dots_to_hyphens}", version.replace('.', "-")),
        ("#{version}", version.to_string()),
    ] {
        out = out.replace(pat, &val);
    }
    if out.contains("#{") {
        bail!("the cask's url uses an interpolation heimr does not support: {out}; pin it by hand");
    }
    Ok(out)
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

pub fn check_source(source: &str, token: &str) -> Result<()> {
    if ["on_arm", "on_intel", "on_arch", "arch arm:"]
        .iter()
        .any(|m| source.contains(m))
    {
        bail!(
            "the cask {token} has architecture-specific stanzas (on_arm/on_intel); pin it by hand"
        );
    }
    let mut block: Option<&str> = None;
    for line in source.lines() {
        let t = line.split(" #").next().unwrap_or(line).trim();
        let Some(outer) = block else {
            if t.starts_with("on_") && t.ends_with(" do") {
                block = Some(indent_of(line));
            }
            continue;
        };
        if t == "end" && indent_of(line) == outer {
            block = None;
        } else if ["version ", "sha256 ", "url "]
            .iter()
            .any(|k| t.starts_with(k))
        {
            bail!(
                "the cask {token} sets its version, checksum or download for particular macOS versions, such as on_ventura; pin it by hand"
            );
        }
    }
    Ok(())
}

pub fn pin_text(
    source: &str,
    token: &str,
    new_token: &str,
    version: &str,
    sha: Option<&str>,
) -> Result<String> {
    if !source.contains(&format!("cask \"{token}\"")) {
        bail!("the source is not the cask {token:?}");
    }
    check_source(source, token)?;
    let mut pin = Pinning {
        out: vec![format!(
            "# Pinned to {version} with `heimr cask pin`; the official {token} cask follows newer releases."
        )],
        has_conflict: source.contains("conflicts_with"),
        has_livecheck: source.contains("livecheck do"),
        inserted: false,
        skipping: None,
        token,
        new_token,
        version,
        sha,
    };
    for line in source.lines() {
        pin.take(line);
    }
    pin.finish()
}

struct Pinning<'a> {
    out: Vec<String>,
    has_conflict: bool,
    has_livecheck: bool,
    inserted: bool,
    skipping: Option<String>,
    token: &'a str,
    new_token: &'a str,
    version: &'a str,
    sha: Option<&'a str>,
}

impl Pinning<'_> {
    fn take(&mut self, line: &str) {
        let l = line.trim_start();
        let indent = indent_of(line);
        if let Some(outer) = &self.skipping {
            let code = l.split('#').next().unwrap_or("").trim_end();
            if code == "end" && indent == outer {
                self.skipping = None;
            }
            return;
        }
        if l.starts_with("livecheck do") {
            self.push_livecheck(indent);
            self.skipping = Some(indent.to_string());
            return;
        }
        let rewritten = self.rewritten(line, l, indent);
        self.out.push(rewritten);
        if l.starts_with("homepage ") && !self.inserted {
            self.inserted = true;
            let extra = self.additions(indent);
            self.out.extend(extra);
        }
    }

    fn push_livecheck(&mut self, indent: &str) {
        let lines = self.livecheck_lines(indent);
        self.out.extend(lines);
        self.has_livecheck = true;
    }

    fn livecheck_lines(&self, indent: &str) -> [String; 3] {
        [
            format!("{indent}livecheck do"),
            format!("{indent}  skip \"pinned to {}\"", self.version),
            format!("{indent}end"),
        ]
    }

    fn additions(&mut self, indent: &str) -> Vec<String> {
        let mut extra = Vec::new();
        if !self.has_conflict {
            extra.push(String::new());
            extra.push(format!("{indent}conflicts_with cask: \"{}\"", self.token));
            self.has_conflict = true;
        }
        if !self.has_livecheck {
            extra.push(String::new());
            extra.extend(self.livecheck_lines(indent));
            self.has_livecheck = true;
        }
        extra
    }

    fn rewritten(&self, line: &str, l: &str, indent: &str) -> String {
        let cask = format!("cask \"{}\"", self.token);
        if l.starts_with(&cask) {
            line.replacen(&cask, &format!("cask \"{}\"", self.new_token), 1)
        } else if l.starts_with("version ") {
            format!("{indent}version \"{}\"", self.version)
        } else if l.starts_with("sha256 ") {
            match self.sha {
                Some(s) => format!("{indent}sha256 \"{s}\""),
                None => format!("{indent}sha256 :no_check"),
            }
        } else {
            line.to_string()
        }
    }

    fn finish(mut self) -> Result<String> {
        if self.skipping.is_some() {
            bail!(
                "the livecheck block of {} never ends; pin it by hand",
                self.token
            );
        }
        if !self.inserted {
            let extra = self.additions("  ");
            if let Some(pos) = self.out.iter().rposition(|l| l.trim() == "end") {
                for (i, l) in extra.into_iter().enumerate() {
                    self.out.insert(pos + i, l);
                }
            }
        }
        let mut text = self.out.join("\n");
        text.push('\n');
        Ok(text)
    }
}

pub fn official_url(name: &str) -> String {
    let path = match name.strip_prefix("font-") {
        Some(rest) => format!(
            "Casks/font/font-{}/{name}.rb",
            rest.chars().next().unwrap_or('a')
        ),
        None => format!("Casks/{}/{name}.rb", name.chars().next().unwrap_or('a')),
    };
    format!("https://raw.githubusercontent.com/Homebrew/homebrew-cask/HEAD/{path}")
}

pub fn own_casks(ctx: &Ctx) -> Result<Vec<(String, CaskFile)>> {
    let dir = ctx.repo.join(DIR);
    if !ctx.sys.is_dir(&dir) {
        return Ok(vec![]);
    }
    let mut out = Vec::new();
    for f in ctx.sys.list_files(&dir)? {
        let Some(token) = crate::taps::ruby_name(&f) else {
            continue;
        };
        let text = ctx
            .sys
            .read(&dir.join(&f))?
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        let mut parsed = parse_cask(&text);
        if parsed.token.is_empty() {
            parsed.token.clone_from(&token);
        }
        parsed.file = f.to_string_lossy().into_owned();
        out.push((token, parsed));
    }
    Ok(out)
}

pub fn list(ctx: &Ctx) -> Result<i32> {
    let casks = own_casks(ctx)?;
    match &ctx.tap {
        Some((name, url)) => ui::note(&format!("tap {name} ({url})")),
        None => ui::warn("no [tap] section: add [tap] name = \"you/mac\" so the casks below can be installed from this repository"),
    }
    if casks.is_empty() {
        ui::done(ui::Mark::Skip, &format!("No own casks under {DIR}/."));
        return Ok(0);
    }
    let found = casks.len();
    let mut rows = ui::Table::new(&["cask", "version", "sha256", "in repo", "url"]).fit(4);
    for (token, c) in casks {
        let full = ctx
            .tap
            .as_ref()
            .map(|(n, _)| format!("{n}/{token}"))
            .unwrap_or(token.clone());
        let layers = ctx.config.layers_with_package(PackageKind::Cask, &full);
        rows.row(vec![
            full,
            c.version.clone().unwrap_or("?".into()),
            match c.sha256.as_deref() {
                Some(":no_check") => "no check".into(),
                Some(s) => ui::truncate(s, 11),
                None => "?".into(),
            },
            if layers.is_empty() {
                "not listed".into()
            } else {
                layers.join(", ")
            },
            c.url.unwrap_or_default(),
        ]);
    }
    ui::table(&rows);
    ui::done(
        ui::Mark::Ok,
        &format!("{}.", crate::output::n(found, "own cask", "own casks")),
    );
    Ok(0)
}

#[derive(Clone, Copy, Debug)]
pub struct Pin<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub no_verify: bool,
}

impl<'a> Pin<'a> {
    pub fn new(name: &'a str, version: &'a str) -> Self {
        Pin {
            name,
            version,
            no_verify: false,
        }
    }

    pub fn no_verify(self, no_verify: bool) -> Self {
        Pin { no_verify, ..self }
    }
}

fn plain_version(version: &str) -> bool {
    !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".,-_+".contains(c))
}

pub fn pin(ctx: &Ctx, state: &mut State, cask: Pin, to: &str) -> Result<i32> {
    let Pin {
        name,
        version,
        no_verify,
    } = cask;
    if !plain_version(version) {
        bail!("{version:?} is not a version heimr can pin; a cask version holds letters, digits and . , - _ + only");
    }
    let (tap, _) = ctx.tap.clone().ok_or_else(|| {
        anyhow!("no [tap] section in {CONFIG_FILE}; add [tap] name = \"you/mac\"")
    })?;
    let layer = ctx.layer_from(to)?;
    let (source, cf) = official_cask(ctx, name)?;
    let sha = if no_verify {
        warn_unverified(&cf, name, version);
        None
    } else {
        let download = pinned_download(&cf, name, version)?;
        Some(download_sha(ctx, &download, version)?)
    };
    let new_token = format!("{}@{}", unnumbered(name), major(version));
    let text = pin_text(&source, name, &new_token, version, sha.as_deref())?;
    let known = own_casks(ctx)?;
    let file = known
        .into_iter()
        .find(|(token, _)| *token == new_token)
        .map_or_else(|| format!("{new_token}.rb"), |(_, c)| c.file);
    let path = ctx.repo.join(DIR).join(&file);
    ctx.sys.write(&path, text.as_bytes(), None)?;
    let full = format!("{tap}/{new_token}");
    let added = list_pinned(ctx, state, &layer, &full)?;
    pin_hints(ctx, name, &file, (&full, added));
    ui::done(
        ui::Mark::Ok,
        &format!(
            "Wrote {}, version {version}, {}, and {} {full} in {}.",
            path.display(),
            if sha.is_some() {
                "sha256 verified against the download"
            } else {
                "sha256 :no_check"
            },
            if added { "listed" } else { "kept" },
            layer.label()
        ),
    );
    Ok(0)
}

fn official_cask(ctx: &Ctx, name: &str) -> Result<(String, CaskFile)> {
    let url = official_url(name);
    let out = ctx.sys.run("curl", &["-fsSL", "--max-time", "60", &url])?;
    if !out.ok() || out.stdout.is_empty() {
        bail!("cannot fetch the official {name} cask from {url}; is the name right?");
    }
    let source = out.stdout_str();
    let cf = parse_cask(&source);
    if cf.token != name {
        bail!("fetched {url}, but it defines {:?}", cf.token);
    }
    check_source(&source, name)?;
    Ok((source, cf))
}

fn download_sha(ctx: &Ctx, download: &str, version: &str) -> Result<String> {
    let tmp: PathBuf = ctx.sys.temp_file("cask.download", b"", 0o600)?;
    let spinner = ui::Spinner::start(&format!("downloading {download}"));
    let o = ctx.sys.run(
        "curl",
        &[
            "-fsSL",
            "--max-time",
            "600",
            "-o",
            &tmp.to_string_lossy(),
            download,
        ],
    );
    spinner.stop();
    let o = o?;
    if !o.ok() {
        let _ = ctx.sys.remove(&tmp);
        bail!("download of {download} failed: {}; is {version} a real version? (--no-verify writes sha256 :no_check)", o.stderr.trim());
    }
    let bytes = ctx.sys.read(&tmp)?;
    let _ = ctx.sys.remove(&tmp);
    let bytes = bytes.ok_or_else(|| anyhow!("download vanished"))?;
    Ok(sha256(&bytes))
}

fn list_pinned(
    ctx: &Ctx,
    state: &mut State,
    layer: &crate::tomlutil::Layer,
    full: &str,
) -> Result<bool> {
    let mut doc = ctx.load_doc()?;
    let added = add_package(&mut doc, layer, PackageKind::Cask, Value::from(full))?;
    ctx.save_doc(&doc)?;
    if ctx.rank(layer).is_some() {
        state.set(
            &crate::model::EntryId::Package(PackageKind::Cask, full.to_string()).key(),
            crate::areas::packages::first_state(ctx, PackageKind::Cask, full),
        );
        state.save(ctx.sys)?;
    }
    Ok(added)
}

fn warn_unverified(cf: &CaskFile, name: &str, version: &str) {
    let fixed = |address: &str| interpolate(address, version).is_ok_and(|d| d == address);
    if cf.url.as_deref().is_some_and(fixed) {
        ui::warn(&format!(
            "{}; heimr cannot determine whether that is {version}",
            always_current(name)
        ));
    }
}

fn always_current(name: &str) -> String {
    format!("the download address of {name} does not contain the version, so it always serves the current file")
}

fn pinned_download(cf: &CaskFile, name: &str, version: &str) -> Result<String> {
    let address = cf
        .url
        .as_deref()
        .ok_or_else(|| anyhow!("the cask has no url"))?;
    let download = interpolate(address, version)?;
    if download == address {
        ui::warn(&format!(
            "{}; heimr cannot determine whether that is {version}, and the checksum only matches the file served today",
            always_current(name)
        ));
    }
    Ok(download)
}

fn removals(ctx: &Ctx, name: &str, listed: &[String]) -> Vec<String> {
    let plain = format!("heimr remove {name} --type cask");
    let (own, others): (Vec<&String>, Vec<&String>) = listed
        .iter()
        .partition(|l| ctx.chain().iter().any(|c| c.label() == **l));
    let mut out: Vec<String> = own.first().map(|_| plain.clone()).into_iter().collect();
    out.extend(
        others
            .iter()
            .map(|l| format!("{plain} --to {}", crate::output::shell_quote(l))),
    );
    out
}

fn managed(ctx: &Ctx) -> Vec<String> {
    let mut macs = ctx.other_machines();
    if !ctx.only_controls() {
        macs.push(ctx.machine.clone());
    }
    macs
}

fn gets_cask(ctx: &Ctx, doc: &toml_edit::DocumentMut, mac: &str, name: &str) -> bool {
    crate::search::machine_gets(ctx, doc, mac, PackageKind::Cask, name).unwrap_or(false)
}

fn still_listed(ctx: &Ctx, name: &str) -> Vec<String> {
    let wanted = ctx
        .load_doc()
        .is_ok_and(|doc| managed(ctx).iter().any(|m| gets_cask(ctx, &doc, m, name)));
    if wanted {
        ctx.config.layers_with_package(PackageKind::Cask, name)
    } else {
        Vec::new()
    }
}

fn same_app_pins(ctx: &Ctx, full: &str) -> Vec<(String, Vec<String>)> {
    let (Ok(doc), Ok(own)) = (ctx.load_doc(), own_casks(ctx)) else {
        return Vec::new();
    };
    let Some((tap, new)) = full.rsplit_once('/') else {
        return Vec::new();
    };
    let keys = |c: &CaskFile| -> Vec<String> {
        c.apps.iter().map(|a| crate::by_hand::app_key(a)).collect()
    };
    let brought: Vec<String> = own
        .iter()
        .filter(|(token, _)| token == new)
        .flat_map(|(_, c)| keys(c))
        .collect();
    let macs = managed(ctx);
    let gets = |mac: &str, name: &str| gets_cask(ctx, &doc, mac, name);
    own.iter()
        .filter(|(token, c)| token != new && keys(c).iter().any(|a| brought.contains(a)))
        .map(|(token, _)| format!("{tap}/{token}"))
        .filter(|old| macs.iter().any(|m| gets(m, old) && gets(m, full)))
        .map(|old| {
            let layers = ctx.config.layers_with_package(PackageKind::Cask, &old);
            (old, layers)
        })
        .collect()
}

fn same_app_hints(ctx: &Ctx, full: &str) -> Vec<(String, String)> {
    let mut next = Vec::new();
    for (old, layers) in same_app_pins(ctx, full) {
        ui::warn(&format!(
            "{} also lists {old}, which brings the same app as {full}; heimr apply cannot install one while the other is there",
            layers.join(", ")
        ));
        next.extend(
            removals(ctx, &old, &layers)
                .into_iter()
                .map(|command| (command, format!("removes {old} from the repo"))),
        );
        let token = old.rsplit('/').next().unwrap_or(&old);
        let listing = ctx.sys.run("brew", &["list", "--cask", token]);
        if listing.is_ok_and(|o| o.ok()) {
            next.push((
                format!("brew uninstall --cask {token}"),
                format!("removes {old} from this Mac"),
            ));
        }
    }
    next
}

fn way_to_macs(ctx: &Ctx, full: &str, added: bool) -> String {
    let tap = ctx.config.root.tap.as_ref();
    let own = tap.is_some_and(|t| t.url.is_none());
    let before = ctx.config.layers_with_package(PackageKind::Cask, full);
    if before.is_empty() {
        return if own {
            "the other Macs receive it with heimr sync and heimr apply".into()
        } else {
            "the other Macs receive it from the tap on brew update".into()
        };
    }
    let (upgrade, install) = if own {
        ("heimr sync and heimr upgrade", "heimr sync and heimr apply")
    } else {
        ("heimr upgrade", "heimr sync, brew update and heimr apply")
    };
    let has_it = format!("Macs that have the cask receive the new version with {upgrade}");
    if added {
        format!("{has_it}, Macs without it receive it with {install}")
    } else {
        has_it
    }
}

fn pin_hints(ctx: &Ctx, name: &str, file: &str, (full, added): (&str, bool)) {
    let mut next = Vec::new();
    let moving = still_listed(ctx, name);
    if !moving.is_empty() {
        ui::warn(&format!(
            "{} still lists the official {name} cask, which conflicts with the pinned one; the next heimr apply would install it again",
            moving.join(", ")
        ));
        next.extend(removals(ctx, name, &moving).into_iter().map(|command| {
            let what = "removes the official cask from the repo".to_string();
            (command, what)
        }));
    }
    if let Ok(o) = ctx.sys.run("brew", &["list", "--cask", name]) {
        if o.ok() {
            ui::warn(&format!(
                "the official {name} cask is installed and conflicts with the pinned one; remove it before heimr apply packages"
            ));
            next.push((
                format!("brew uninstall --cask {name}"),
                "removes the official cask".to_string(),
            ));
        }
    }
    next.extend(same_app_hints(ctx, full));
    next.push((
        "heimr commit --push".to_string(),
        format!("shares {DIR}/{file}; {}", way_to_macs(ctx, full, added)),
    ));
    if next.len() > ui::MOST_HINTS {
        for (command, what) in &next {
            ui::note(&format!("`{command}` {what}"));
        }
        return;
    }
    ui::blank();
    ui::hints(&next);
}
