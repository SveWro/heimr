use super::*;
use crate::areas::packages::PackageKind;

pub fn prune(ctx: &Ctx, options: crate::prune::PruneOptions) -> Result<i32> {
    let crate::prune::PruneOptions { zap, yes } = options;
    if !ctx.is_managed(AreaKind::Packages) {
        bail!("packages are not managed on this Mac (manage.packages = false); nothing to prune");
    }
    let text = prune_brewfile(ctx)?;
    let file = ctx.sys.temp_file("Brewfile", text.as_bytes(), 0o600)?;
    let path = file.to_string_lossy().into_owned();
    let run = Pruning {
        ctx,
        file,
        path,
        zap,
    };
    let found = match run.preview() {
        Ok(found) => found,
        Err(e) => {
            run.forget();
            return Err(e);
        }
    };
    if !found.answered {
        run.forget();
        bail!(
            "brew bundle cleanup failed, so heimr cannot tell what is left to remove{}",
            if found.why.is_empty() {
                String::new()
            } else {
                format!(": {}", found.why)
            }
        );
    }
    let count: usize = found.groups.iter().map(|(_, names)| names.len()).sum();
    let alone = note_left_alone(ctx);
    if count == 0 && !found.cleanup {
        run.forget();
        ui::done(Mark::Ok, nothing_to_remove(alone));
        return Ok(0);
    }
    ui::note(&format!(
        "compared with {} as {}",
        ui::tilde(&ctx.home, &ctx.repo),
        ctx.machine
    ));
    show_found(&found);
    if !yes {
        run.forget();
        return Ok(preview_only(&found.groups, zap));
    }
    if count > 0 && ctx.desired.formulae.is_empty() && ctx.desired.casks.is_empty() {
        run.forget();
        ui::failure(&nothing_listed(ctx, count));
        return Ok(2);
    }
    run.remove(found)
}

fn nothing_to_remove(alone: bool) -> &'static str {
    if alone {
        "Nothing else to remove."
    } else {
        "Nothing to remove; every package is in the repo."
    }
}

fn cleaned_by_homebrew(ctx: &Ctx, kind: PackageKind) -> bool {
    let d = &ctx.desired;
    match kind {
        PackageKind::Vscode => !d.vscode.is_empty(),
        PackageKind::Go => !d.go.is_empty(),
        PackageKind::Npm => !d.npm.is_empty(),
        PackageKind::Uv => !d.uv.is_empty(),
        PackageKind::Mas => !d.appstore.is_empty(),
        PackageKind::Cargo => false,
        PackageKind::Tap | PackageKind::Formula | PackageKind::Cask => true,
    }
}

fn note_left_alone(ctx: &Ctx) -> bool {
    let entries = packages::Packages.entries(ctx).unwrap_or_default();
    let alone: Vec<String> = entries
        .iter()
        .filter(|e| e.repo.is_none() && e.unreadable.is_none())
        .filter(|e| {
            let by_hand = matches!(e.mac, Some(Val::Manual(_)));
            let kind = e.id.package().map(|(kind, _)| kind);
            by_hand || kind.is_some_and(|k| !cleaned_by_homebrew(ctx, k))
        })
        .map(|e| e.label.clone())
        .collect();
    let (crates, named): (Vec<String>, Vec<String>) =
        alone.into_iter().partition(|l| l.starts_with("cargo "));
    if !named.is_empty() {
        ui::note(&format!(
            "left alone: {}; apps installed by hand and sources the repo lists nothing from go only by name, as in heimr prune <name>",
            named.join(", ")
        ));
    }
    if !crates.is_empty() {
        ui::note(&format!(
            "left alone: {}; cargo uninstall <name> removes a crate",
            crates.join(", ")
        ));
    }
    !(named.is_empty() && crates.is_empty())
}

fn nothing_listed(ctx: &Ctx, count: usize) -> ui::Failure {
    ui::Failure {
        what: "Nothing removed".into(),
        why: vec![format!(
            "{CONFIG_FILE} lists no formula and no cask for {}, so this would remove everything Homebrew installed here, {}; list what should stay first, or name what should go",
            ctx.machine,
            n(count, "package", "packages")
        )],
        commands: vec![
            "heimr capture packages".into(),
            "heimr prune <name> --yes".into(),
        ],
    }
}

fn own_lines(ctx: &Ctx, installed: &packages::Installed, text: &str) -> Vec<String> {
    let d = &ctx.desired;
    let needed: Vec<&str> = [
        ("mas", true),
        ("rust", !d.cargo.is_empty()),
        ("go", !d.go.is_empty()),
        ("node", !d.npm.is_empty()),
        ("uv", !d.uv.is_empty()),
    ]
    .into_iter()
    .filter(|(_, wanted)| *wanted)
    .map(|(name, _)| name)
    .collect();
    let mut names: Vec<&String> = installed
        .formulae
        .iter()
        .filter(|f| {
            let short = f.rsplit('/').next().unwrap_or(f);
            short == "heimr" || needed.contains(&f.as_str())
        })
        .collect();
    names.sort();
    let mut lines: Vec<String> = names
        .into_iter()
        .map(|f| format!("brew {}", packages::rb(f)))
        .collect();
    if !d.vscode.is_empty() && installed.casks.contains("visual-studio-code") {
        lines.push(format!("cask {}", packages::rb("visual-studio-code")));
    }
    lines
        .into_iter()
        .filter(|line| !text.lines().any(|l| l == line))
        .collect()
}

fn prune_brewfile(ctx: &Ctx) -> Result<String> {
    let mut text = packages::brewfile(&ctx.desired, &ctx.home, None);
    let installed = packages::read_installed(ctx.sys)?;
    if !ctx.desired.uv.is_empty() {
        text = uv_as_dumped(ctx, text);
    }
    let (mut lines, kept) = ignored_lines(ctx, &installed);
    lines.extend(own_lines(ctx, &installed, &text));
    for line in &lines {
        text.push_str(line);
        text.push('\n');
    }
    if !kept.is_empty() {
        ui::note(&format!(
            "kept because they are listed under ignore: {}",
            kept.join(", ")
        ));
    }
    Ok(text)
}

fn uv_as_dumped(ctx: &Ctx, mut text: String) -> String {
    let spelled = packages::uv_spellings(ctx.sys);
    for name in &ctx.desired.uv {
        let same = |bare: &str| packages::same_package(packages::PackageKind::Uv, bare, name);
        if let Some((_, dump)) = spelled.iter().find(|(bare, _)| same(bare)) {
            if dump != name {
                text = text.replace(
                    &format!("uv {}\n", packages::rb(name)),
                    &format!("uv {}\n", packages::rb(dump)),
                );
            }
        }
    }
    text
}

fn show_found(found: &Preview) {
    ui::facts(
        &found
            .groups
            .iter()
            .map(|(kind, names)| (kind.clone(), names.join(", ")))
            .collect::<Vec<_>>(),
    );
    if found.cleanup {
        ui::note("brew cleanup also runs, which deletes old versions and the download cache");
    }
}

fn preview_only(groups: &Groups, zap: bool) -> i32 {
    if zap && has_casks(groups) {
        ui::note("--zap also lets Homebrew delete the leftovers that these casks list, outside your home folder too");
    }
    ui::blank();
    ui::hint(
        if zap {
            "heimr prune --zap --yes"
        } else {
            "heimr prune --yes"
        },
        "removes what is listed above",
    );
    ui::done(Mark::Skip, "Preview only; nothing was removed.");
    2
}

fn has_casks(groups: &Groups) -> bool {
    groups
        .iter()
        .any(|(kind, names)| kind == "casks" && !names.is_empty())
}

struct Pruning<'a> {
    ctx: &'a Ctx<'a>,
    file: PathBuf,
    path: String,
    zap: bool,
}

impl Pruning<'_> {
    fn preview(&self) -> Result<Preview> {
        let spinner = ui::Spinner::start("asking Homebrew what is installed but not in the repo");
        let out = self.ctx.sys.run_env(
            "brew",
            &[
                "bundle",
                "cleanup",
                "--no-cargo",
                "--file",
                self.path.as_str(),
            ],
            &runner::BREW_ENV,
        );
        spinner.stop();
        let out = out?;
        let text = format!("{}{}", out.stdout_str(), out.stderr);
        let (groups, cleanup) = cleanup_groups(&text);
        let would = !groups.is_empty() || text.contains("brew bundle cleanup --force");
        let answered = out.ok() || (out.code == 1 && would);
        let why = if answered {
            String::new()
        } else {
            cleanup_failure(&format!("{}\n{}", out.stderr, out.stdout_str()))
        };
        Ok(Preview {
            groups,
            cleanup,
            answered,
            why,
        })
    }

    fn forget(&self) {
        let _ = self.ctx.sys.remove(&self.file);
    }

    fn remove(&self, found: Preview) -> Result<i32> {
        let ctx = self.ctx;
        let (apps, names) = split_apps(&found.groups);
        let items: Vec<runner::Item> = names
            .iter()
            .map(|n| runner::Item::new(n, n.rsplit('/').next().unwrap_or(n), ""))
            .collect();
        let args = self.removal_args(!apps.is_empty());
        let trusted = trusted_entries(ctx);
        let (outcome, mut reported) = if !names.is_empty() || found.cleanup {
            let rights =
                has_casks(&found.groups).then(|| runner::Rights::ask(ctx, root_reason(&[])));
            let held = rights.as_ref().is_some_and(runner::Rights::held);
            let (o, first) = self.remove_packages(&args, &items, held);
            (Some(o), first)
        } else {
            (None, vec![false; items.len()])
        };
        let app_pairs = app_items(&apps);
        let app_rights = (!apps.is_empty()).then(|| runner::Rights::ask(ctx, root_reason(&apps)));
        let rooted = app_rights.as_ref().is_some_and(runner::Rights::held);
        let app_outcome = self.remove_apps(&apps, &app_pairs, rooted);
        drop(app_rights);
        let failed = outcome.as_ref().is_some_and(|o| o.is_err())
            || app_outcome.as_ref().is_some_and(|o| o.is_err());
        let kept = trusted.as_deref().map_or(0, |before| {
            let tried: HashSet<String> = names.iter().cloned().collect();
            restore_trust(ctx, before, Some(&tried)).kept
        });
        let after = (!failed).then(|| self.preview());
        self.forget();
        let outcome = outcome.transpose()?;
        let app_outcome = app_outcome.transpose()?;
        if let Some(o) = &outcome {
            for (seen, now) in reported.iter_mut().zip(&o.reported) {
                *seen |= *now;
            }
        }
        let app_reported: Vec<bool> = app_outcome
            .as_ref()
            .map(|o| o.reported.clone())
            .unwrap_or_default();
        let (left, checked) = left_after(after, &names, &apps);
        let removed = Removed {
            names,
            apps,
            app_pairs,
            rooted,
            reported,
            app_reported,
            left,
            checked,
            outcome,
            app_outcome,
            kept,
        };
        Ok(removed.report(ctx, trusted.as_deref()))
    }

    fn removal_args(&self, store_apps: bool) -> Vec<&str> {
        let mut args = vec![
            "bundle",
            "cleanup",
            "--no-cargo",
            "--file",
            self.path.as_str(),
            "--force",
        ];
        if self.zap {
            args.push("--zap");
        }
        if store_apps {
            args.push("--no-mas");
        }
        args
    }

    fn remove_packages(
        &self,
        args: &[&str],
        items: &[runner::Item],
        rooted: bool,
    ) -> (Result<runner::Outcome>, Vec<bool>) {
        let removal = |rooted: bool| {
            runner::run(
                self.ctx,
                &runner::Job {
                    tag: "prune",
                    title: "Removing",
                    tool: runner::Tool::Brew,
                    cmd: "brew",
                    args,
                    env: &runner::BREW_ENV,
                    items,
                    keep_root: rooted,
                },
            )
        };
        let first = removal(rooted);
        let again = first
            .as_ref()
            .ok()
            .and_then(|o| runner::rights_again(self.ctx, o, rooted, items));
        match (first, again) {
            (Ok(o), Some(_rights)) => {
                let seen = o.reported.clone();
                (removal(true), seen)
            }
            (other, _) => (other, vec![false; items.len()]),
        }
    }

    fn remove_apps(
        &self,
        apps: &[String],
        app_pairs: &[(String, runner::Item)],
        rooted: bool,
    ) -> Option<Result<runner::Outcome>> {
        if app_pairs.is_empty() || !rooted {
            if !apps.is_empty() && !rooted {
                ui::note(&format!(
                    "left out because {} a password: {}; run heimr prune in a terminal to enter it",
                    if apps.len() == 1 {
                        "it needs"
                    } else {
                        "they need"
                    },
                    apps.join(", ")
                ));
            }
            return None;
        }
        let app_items: Vec<runner::Item> = app_pairs.iter().map(|(_, i)| i.clone()).collect();
        let ids: Vec<String> = app_items.iter().map(|i| i.key.clone()).collect();
        let mas = match runner::mas_for_root(self.ctx) {
            Ok(m) => m,
            Err(why) => return Some(Err(anyhow::Error::msg(why))),
        };
        let mut mas_args = vec!["-n", mas.as_str(), "uninstall"];
        mas_args.extend(ids.iter().map(String::as_str));
        Some(runner::run(
            self.ctx,
            &runner::Job {
                tag: "prune",
                title: "App Store",
                tool: runner::Tool::AppStore,
                cmd: runner::SUDO,
                args: &mas_args,
                env: &[],
                items: &app_items,
                keep_root: true,
            },
        ))
    }
}

fn split_apps(groups: &Groups) -> (Vec<String>, Vec<String>) {
    let (apps, packages): (Vec<_>, Vec<_>) =
        groups.iter().partition(|(kind, _)| kind == APP_STORE_GROUP);
    let names = |part: Vec<&(String, Vec<String>)>| -> Vec<String> {
        part.into_iter().flat_map(|(_, n)| n.clone()).collect()
    };
    (names(apps), names(packages))
}

fn root_reason(apps: &[String]) -> &'static str {
    if apps.is_empty() {
        "removing apps may need administrator rights"
    } else {
        "removing App Store apps needs administrator rights"
    }
}

fn app_items(apps: &[String]) -> Vec<(String, runner::Item)> {
    apps.iter()
        .filter_map(|a| {
            let id = app_store_id(a)?;
            let name = a.rsplit_once(" (").map(|(n, _)| n).unwrap_or(a);
            let mut item = runner::Item::new(id, name, "");
            item.names = vec![id.to_string(), name.to_string()];
            Some((a.clone(), item))
        })
        .collect()
}

fn left_after(
    after: Option<Result<Preview>>,
    names: &[String],
    apps: &[String],
) -> (HashSet<String>, bool) {
    match after {
        Some(Ok(p)) if p.answered => (p.groups.into_iter().flat_map(|(_, n)| n).collect(), true),
        _ => {
            ui::warn(
                "brew bundle cleanup did not answer afterwards, so heimr cannot tell what is gone",
            );
            (names.iter().chain(apps).cloned().collect(), false)
        }
    }
}

struct Removed {
    names: Vec<String>,
    apps: Vec<String>,
    app_pairs: Vec<(String, runner::Item)>,
    rooted: bool,
    reported: Vec<bool>,
    app_reported: Vec<bool>,
    left: HashSet<String>,
    checked: bool,
    outcome: Option<runner::Outcome>,
    app_outcome: Option<runner::Outcome>,
    kept: usize,
}

impl Removed {
    fn report(&self, ctx: &Ctx, trusted: Option<&[(String, String)]>) -> i32 {
        self.marks();
        let tried = self.tried();
        let gone = tried.iter().filter(|n| !self.left.contains(**n)).count();
        if let Some(before) = trusted {
            let removed: Option<HashSet<String>> = self.checked.then(|| {
                tried
                    .iter()
                    .filter(|n| !self.left.contains(**n))
                    .map(|n| n.to_string())
                    .collect()
            });
            let mut trust = restore_trust(ctx, before, removed.as_ref());
            trust.kept += self.kept;
            trust.show();
        }
        let broken = self
            .outcome
            .iter()
            .chain(self.app_outcome.iter())
            .any(|o| o.code != 0);
        if gone < tried.len() || broken {
            self.log_notes(ctx);
        }
        self.finish(gone, tried.len(), broken)
    }

    fn mark(&self, name: &str, reported: bool) {
        if !self.checked {
            if !reported {
                ui::mark(Mark::Warn, &format!("not checked: {name}"));
            }
        } else if self.left.contains(name) {
            ui::mark(Mark::Fail, &format!("still there: {name}"));
        } else if !reported {
            ui::mark(Mark::Ok, &format!("{name} removed"));
        }
    }

    fn marks(&self) {
        for (i, name) in self.names.iter().enumerate() {
            self.mark(name, self.reported[i]);
        }
        if self.rooted {
            for (i, (label, _)) in self.app_pairs.iter().enumerate() {
                self.mark(label, self.app_reported.get(i).copied().unwrap_or(false));
            }
        }
    }

    fn tried(&self) -> Vec<&String> {
        let tried_apps: &[String] = if self.rooted { &self.apps } else { &[] };
        self.names.iter().chain(tried_apps).collect()
    }

    fn log_notes(&self, ctx: &Ctx) {
        for o in self.outcome.iter().chain(self.app_outcome.iter()) {
            if let Some(p) = &o.log {
                ui::note(&format!(
                    "the full output is in {}",
                    ui::tilde(&ctx.home, p)
                ));
            }
        }
    }

    fn finish(&self, gone: usize, tried: usize, broken: bool) -> i32 {
        let apps = self.apps.len();
        let skipped = if apps == 0 || self.rooted {
            String::new()
        } else {
            format!(
                "; {} left out because no password was given",
                n(apps, "App Store app", "App Store apps")
            )
        };
        if !self.checked {
            ui::done(
                Mark::Warn,
                &format!(
                    "Ran the removal of {}, but could not check the result{skipped}.",
                    n(tried, "package", "packages")
                ),
            );
            return 1;
        }
        if tried == 0 && !skipped.is_empty() {
            ui::done(
                Mark::Skip,
                &format!(
                    "Nothing removed; {} {} left out.",
                    n(apps, "App Store app", "App Store apps"),
                    if apps == 1 { "was" } else { "were" }
                ),
            );
            return 2;
        }
        let mark = if gone < tried {
            Mark::Fail
        } else if !skipped.is_empty() {
            Mark::Warn
        } else {
            Mark::Ok
        };
        let text = if tried == 0 {
            "No package removed; brew cleanup cleared old versions and the download cache."
                .to_string()
        } else if gone == tried {
            format!("Removed {}{skipped}.", n(gone, "package", "packages"))
        } else {
            format!(
                "Removed {gone} of {tried}; {} still there{skipped}.",
                tried - gone
            )
        };
        ui::done(mark, &text);
        if gone < tried || broken {
            1
        } else {
            0
        }
    }
}

fn trusted_entries(ctx: &Ctx) -> Option<Vec<(String, String)>> {
    let out = ctx
        .sys
        .run_env("brew", &["trust", "--json=v1"], &runner::BREW_ENV)
        .ok()?;
    if !out.ok() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let mut list = Vec::new();
    for (key, flag) in [
        ("taps", "--tap"),
        ("formulae", "--formula"),
        ("casks", "--cask"),
        ("commands", "--command"),
    ] {
        for name in v[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str())
        {
            list.push((flag.to_string(), name.to_string()));
        }
    }
    Some(list)
}

fn tapped(ctx: &Ctx) -> Option<Vec<(String, String)>> {
    let out = ctx
        .sys
        .run_env(
            "brew",
            &["tap-info", "--json", "--installed"],
            &runner::BREW_ENV,
        )
        .ok()
        .filter(|o| o.ok())?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(
        v.as_array()?
            .iter()
            .filter_map(|t| {
                let name = t["name"].as_str()?.to_lowercase();
                Some((name, remote_key(t["remote"].as_str().unwrap_or_default())))
            })
            .collect(),
    )
}

fn remote_like(name: &str) -> bool {
    name.contains("://")
        || name.starts_with(['/', '.', '~'])
        || name
            .split_once(':')
            .is_some_and(|(host, rest)| !host.contains('/') && !rest.is_empty())
}

fn remote_key(url: &str) -> String {
    let mut s = url.trim().to_lowercase();
    for scheme in ["git+ssh://", "ssh://", "https://", "http://", "git://"] {
        if let Some(rest) = s.strip_prefix(scheme) {
            s = rest.to_string();
            break;
        }
    }
    if let Some((user, rest)) = s.split_once('@') {
        if !user.contains('/') {
            s = rest.to_string();
        }
    }
    if let Some((host, rest)) = s.split_once(':') {
        if !host.contains('/') {
            s = format!("{host}/{}", rest.trim_start_matches('/'));
        }
    }
    s.trim_end_matches('/').trim_end_matches(".git").to_string()
}

#[derive(Default)]
struct Trust {
    kept: usize,
    lost: Vec<(String, String)>,
    gone: Vec<String>,
    unnamed: Vec<String>,
}

fn restore_trust(
    ctx: &Ctx,
    before: &[(String, String)],
    removed: Option<&HashSet<String>>,
) -> Trust {
    let mut trust = Trust::default();
    let Some(now) = trusted_entries(ctx) else {
        return trust;
    };
    let lost: Vec<&(String, String)> = before.iter().filter(|e| !now.contains(e)).collect();
    if lost.is_empty() {
        return trust;
    }
    let taps = tapped(ctx);
    for (flag, name) in lost {
        if flag != "--tap" && remote_like(name) {
            trust.unnamed.push(name.clone());
            continue;
        }
        if !restorable(taps.as_deref(), flag, name, removed) {
            trust.gone.push(name.clone());
            continue;
        }
        let ok = ctx
            .sys
            .run_env("brew", &["trust", flag, name], &runner::BREW_ENV)
            .map(|o| o.ok())
            .unwrap_or(false);
        if ok {
            trust.kept += 1;
        } else {
            trust.lost.push((flag.clone(), name.clone()));
        }
    }
    trust
}

fn restorable(
    taps: Option<&[(String, String)]>,
    flag: &str,
    name: &str,
    removed: Option<&HashSet<String>>,
) -> bool {
    let Some(taps) = taps else {
        return true;
    };
    let still_tapped = |tap: &str| taps.iter().any(|(t, _)| *t == tap.to_lowercase());
    let parts: Vec<&str> = name.split('/').collect();
    if flag == "--tap" && remote_like(name) {
        let key = remote_key(name);
        taps.iter().any(|(_, remote)| *remote == key)
    } else if flag == "--tap" {
        still_tapped(name)
    } else {
        let item = *parts.last().unwrap_or(&"");
        parts.len() >= 3
            && still_tapped(&format!("{}/{}", parts[0], parts[1]))
            && !removed.is_some_and(|r| r.contains(name) || r.contains(item))
    }
}

impl Trust {
    fn show(&self) {
        for (flag, name) in &self.lost {
            ui::note(&format!(
                "Homebrew no longer trusts {name}; brew trust {flag} {name} trusts it again"
            ));
        }
        if self.kept > 0 {
            ui::note(&format!(
                "kept Homebrew's trust in {}, which brew bundle cleanup resets",
                n(self.kept, "entry", "entries")
            ));
        }
        if !self.gone.is_empty() {
            ui::note(&format!(
                "Homebrew no longer trusts what prune removed: {}",
                self.gone.join(", ")
            ));
        }
        if !self.unnamed.is_empty() {
            ui::note(&format!(
                "Homebrew no longer trusts {}; brew trust does not take names that contain a tap URL or path, so trust these again after you next install from that tap",
                self.unnamed.join(", ")
            ));
        }
    }
}

type Groups = Vec<(String, Vec<String>)>;

struct Preview {
    groups: Groups,
    cleanup: bool,
    answered: bool,
    why: String,
}

fn cleanup_failure(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines
        .iter()
        .find_map(|l| l.strip_prefix("Error:"))
        .map(|l| l.trim().to_string())
        .or_else(|| lines.last().map(|l| l.to_string()))
        .unwrap_or_default()
}

const APP_STORE_GROUP: &str = "Mac App Store apps";

fn app_store_id(item: &str) -> Option<&str> {
    item.rsplit_once(" (")
        .and_then(|(_, id)| id.strip_suffix(')'))
        .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
}

fn cleanup_groups(text: &str) -> (Groups, bool) {
    let mut groups: Groups = Vec::new();
    let mut cleanup = false;
    let mut open = false;
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        let heading = if t == "Would untap:" {
            Some("taps".to_string())
        } else {
            t.strip_prefix("Would uninstall ")
                .and_then(|h| h.strip_suffix(':'))
                .map(String::from)
        };
        if let Some(h) = heading {
            groups.push((h, Vec::new()));
            open = true;
            continue;
        }
        if t.starts_with("Run `brew bundle cleanup") {
            open = false;
            continue;
        }
        if t.starts_with("Would remove") || t.starts_with("==>") || t.contains("brew cleanup") {
            cleanup = true;
            open = false;
            continue;
        }
        if open {
            if let Some((kind, names)) = groups.last_mut() {
                if kind == APP_STORE_GROUP {
                    names.push(t.to_string());
                } else {
                    names.extend(t.split_whitespace().map(String::from));
                }
            }
        }
    }
    (groups, cleanup)
}
