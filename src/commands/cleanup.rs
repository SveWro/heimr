use super::*;
use crate::areas::packages::PackageKind;
use crate::areas::system::{login_shell_from, OTHER_SHELL};
use crate::services::{still_declared, Services, Stopped};
use crate::taps::{remote_like, same_place, trusted_entries};

pub fn prune(ctx: &Ctx, options: crate::prune::PruneOptions) -> Result<i32> {
    let crate::prune::PruneOptions { zap, yes, .. } = options;
    if !ctx.is_managed(AreaKind::Packages) {
        bail!("packages are not managed on this Mac (manage.packages = false); nothing to prune");
    }
    let PruneFile {
        text,
        borrowed,
        shell,
    } = prune_brewfile(ctx)?;
    let file = ctx.sys.temp_file("Brewfile", text.as_bytes(), 0o600)?;
    let path = file.to_string_lossy().into_owned();
    let run = Pruning {
        ctx,
        file,
        path,
        zap,
        borrowed,
    };
    let found = run.found().inspect_err(|_| run.forget())?;
    let count: usize = found.groups.iter().map(|(_, names)| names.len()).sum();
    let alone = note_left_alone(ctx) || shell;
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
    show_found(&found, count, alone);
    if zap {
        zap_notes(ctx, &found.groups).inspect_err(|_| run.forget())?;
    }
    let services = services_of(ctx, &found.groups);
    if !yes {
        run.forget();
        services.show();
        still_declared(ctx, &formulae_of(&found.groups));
        return Ok(preview_only(zap, count));
    }
    if count > 0 && ctx.desired.formulae.is_empty() && ctx.desired.casks.is_empty() {
        run.forget();
        ui::failure(&nothing_listed(ctx, count, zap));
        return Ok(2);
    }
    match services.stop_first(ctx) {
        Ok(stopped) => {
            still_declared(ctx, &formulae_of(&found.groups));
            run.remove(found, stopped)
        }
        Err(code) => {
            run.forget();
            Ok(code)
        }
    }
}

fn services_of(ctx: &Ctx, groups: &Groups) -> Services {
    Services::of(ctx, &formulae_of(groups))
}

fn formulae_of(groups: &Groups) -> Vec<&str> {
    let formulae = groups.iter().filter(|(kind, _)| kind == "formulae");
    formulae
        .flat_map(|(_, names)| names.iter().map(String::as_str))
        .collect()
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
    let entries = packages::Packages.entries(ctx).unwrap_or_else(|e| {
        ui::warn(&format!(
            "heimr could not read what else is installed, so it does not list what it leaves unchanged: {e}"
        ));
        Vec::new()
    });
    let not_loaded = |e: &&Entry| {
        let note = e.note.as_deref().unwrap_or_default();
        e.repo.is_none() && note.contains(packages::NOT_LOADED)
    };
    let unseen: Vec<&str> = entries
        .iter()
        .filter(not_loaded)
        .map(|e| e.label.as_str())
        .collect();
    if !unseen.is_empty() {
        let (them, go) = if unseen.len() == 1 {
            ("it", "it is removed")
        } else {
            ("them", "they are removed")
        };
        ui::note(&format!(
            "left unchanged: {}; Homebrew does not read {them} on this Mac, so {go} only by name, as in heimr prune <name>",
            unseen.join(", ")
        ));
    }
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
            "left unchanged: {}; apps installed by hand and sources the repo lists nothing from are removed only by name, as in heimr prune <name>",
            named.join(", ")
        ));
    }
    if !crates.is_empty() {
        ui::note(&format!(
            "left unchanged: {}; Cargo crates are removed only by name, as in heimr prune <name>",
            crates.join(", ")
        ));
    }
    !(named.is_empty() && crates.is_empty() && unseen.is_empty())
}

fn nothing_listed(ctx: &Ctx, count: usize, zap: bool) -> ui::Failure {
    ui::Failure {
        what: "Nothing removed".into(),
        why: vec![format!(
            "{CONFIG_FILE} lists no formula and no cask for {}, so this would remove everything Homebrew installed here, {}; list what should remain first, or name what should be removed",
            ctx.machine,
            n(count, "package", "packages")
        )],
        commands: vec![
            "heimr capture packages".into(),
            if zap {
                "heimr prune <name> --zap --yes".into()
            } else {
                "heimr prune <name> --yes".into()
            },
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
            crate::prune::is_heimr(f)
                || needed.contains(&f.as_str())
                || (f.as_str() == "rustup" && needed.contains(&"rust"))
                || f.split_once('@').is_some_and(|(tool, _)| {
                    ["go", "node"].contains(&tool) && needed.contains(&tool)
                })
        })
        .collect();
    names.sort();
    let mut lines: Vec<String> = names
        .into_iter()
        .map(|f| format!("brew {}", packages::rb(f)))
        .collect();
    lines.extend(renamed_lines(d, installed));
    lines.extend(versioned_lines(ctx, installed));
    if !d.npm.is_empty() {
        lines.push(format!("npm {}", packages::rb("corepack")));
    }
    if !d.vscode.is_empty() {
        lines.extend(
            packages::editor_casks(ctx.sys, installed)
                .into_iter()
                .map(|cask| format!("cask {}", packages::rb(cask))),
        );
    }
    lines
        .into_iter()
        .filter(|line| !text.lines().any(|l| l == line))
        .collect()
}

fn renamed_lines(d: &crate::config::Desired, installed: &packages::Installed) -> Vec<String> {
    let formulae = d.formulae.iter().map(|f| (PackageKind::Formula, "brew", f));
    let casks = d.casks.iter().map(|c| (PackageKind::Cask, "cask", &c.name));
    formulae
        .chain(casks)
        .filter_map(|(kind, word, listed)| {
            let real = installed.installed_as(kind, listed)?;
            Some(format!("{word} {}", packages::rb(&real)))
        })
        .collect()
}

fn listed_tools(d: &crate::config::Desired) -> [(PackageKind, &Vec<String>); 4] {
    [
        (PackageKind::Vscode, &d.vscode),
        (PackageKind::Go, &d.go),
        (PackageKind::Npm, &d.npm),
        (PackageKind::Uv, &d.uv),
    ]
}

fn versioned_lines(ctx: &Ctx, installed: &packages::Installed) -> Vec<String> {
    let mut lines = Vec::new();
    for (kind, listed) in listed_tools(&ctx.desired) {
        let here: Vec<&String> = listed
            .iter()
            .filter_map(|name| installed.listed_with_version(kind, name))
            .collect();
        if here.is_empty() {
            continue;
        }
        let spelled = match kind {
            PackageKind::Uv => packages::uv_spellings(ctx.sys),
            _ => Vec::new(),
        };
        for name in here {
            let dumped = spelled.iter().find(|(bare, _)| bare == name);
            let kept = match kind {
                PackageKind::Vscode => name.to_lowercase(),
                _ => dumped.map_or(name, |(_, dump)| dump).clone(),
            };
            lines.push(format!("{kind} {}", packages::rb(&kept)));
        }
    }
    lines
}

fn refuse_unread(ctx: &Ctx, installed: &packages::Installed) -> Result<()> {
    let versioned = |kind: PackageKind| {
        listed_tools(&ctx.desired).iter().any(|(k, listed)| {
            let mut names = listed.iter();
            *k == kind && names.any(|n| packages::listed_version(kind, n).is_some())
        })
    };
    let silent: Vec<&str> = installed
        .unread()
        .into_iter()
        .filter(|(kind, _)| cleaned_by_homebrew(ctx, *kind))
        .filter(|(kind, _)| !ctx.desired.ignore.is_empty() || versioned(*kind))
        .map(|(_, source)| source)
        .collect();
    if silent.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "heimr could not read what is installed from {}, so it cannot keep what is listed there with a version or under ignore; nothing was removed",
        silent.join(", ")
    )
}

struct PruneFile {
    text: String,
    borrowed: Vec<String>,
    shell: bool,
}

fn prune_brewfile(ctx: &Ctx) -> Result<PruneFile> {
    let mut installed = packages::read_installed(ctx.sys)?;
    packages::follow_aliases(ctx, &mut installed);
    refuse_unread(ctx, &installed)?;
    let (desired, mut taps) = loadable(ctx, &installed);
    let mut text = packages::brewfile(&desired, &ctx.home, None);
    if !ctx.desired.uv.is_empty() {
        text = uv_as_dumped(ctx, text);
    }
    let (mut lines, kept) = ignored_lines(ctx, &installed);
    lines.extend(own_lines(ctx, &installed, &text));
    let shell = login_shell_line(ctx, &installed).filter(|(line, _)| {
        let mut all = text.lines().chain(lines.iter().map(String::as_str));
        !all.any(|l| l == line)
    });
    if let Some((line, formula)) = &shell {
        lines.push(line.clone());
        taps.extend(formula.rsplit_once('/').map(|(tap, _)| tap.to_string()));
    }
    lines.retain(|line| !not_loaded_line(&installed, line));
    taps.retain(|tap| !has_tap_line(&text, tap));
    let mut taps: Vec<String> = taps.into_iter().collect();
    taps.sort();
    lines.extend(taps.iter().map(|tap| format!("tap {}", packages::rb(tap))));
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
    if let Some((_, formula)) = &shell {
        note_login_shell(formula);
    }
    let borrowed = keep_needed(&installed, &mut text);
    Ok(PruneFile {
        text,
        borrowed,
        shell: shell.is_some(),
    })
}

fn login_shell_line(ctx: &Ctx, installed: &packages::Installed) -> Option<(String, String)> {
    let ids = installed.versions.keys();
    let formulae: Vec<&str> = ids
        .filter_map(|id| id.package_of(PackageKind::Formula))
        .collect();
    let (formula, _) = login_shell_from(ctx.sys, &formulae)?;
    let formula = installed.real_formula(&formula).unwrap_or(formula);
    Some((format!("brew {}", packages::rb(&formula)), formula))
}

fn note_login_shell(formula: &str) {
    ui::note(&format!(
        "kept because it is the login shell: {formula}; without it new terminal windows and SSH sessions do not start. To remove it, first switch to another shell with {OTHER_SHELL}"
    ));
}

fn loadable(
    ctx: &Ctx,
    installed: &packages::Installed,
) -> (crate::config::Desired, HashSet<String>) {
    let mut desired = ctx.desired.clone();
    let mut unread: Vec<String> = installed.not_loaded.clone();
    let from_tap = |name: &str| name.split('/').count() == 3;
    desired.casks.retain(|c| {
        let absent = from_tap(&c.name) && !installed.is_cask_name(&c.name);
        if absent {
            unread.push(c.name.to_lowercase());
        }
        !absent
    });
    desired.formulae.retain(|f| {
        let absent = from_tap(f) && !installed.has_formula(f);
        if absent {
            unread.push(f.to_lowercase());
        }
        !absent && !installed.is_not_loaded(f)
    });
    let taps = unread
        .iter()
        .filter_map(|full| full.rsplit_once('/'))
        .map(|(tap, _)| tap.to_string())
        .collect();
    (desired, taps)
}

fn has_tap_line(text: &str, tap: &str) -> bool {
    let start = format!("tap {}", packages::rb(tap));
    text.to_lowercase().lines().any(|l| {
        l.strip_prefix(&start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(','))
    })
}

fn keep_needed(installed: &packages::Installed, text: &mut String) -> Vec<String> {
    let listed: HashSet<String> = text
        .lines()
        .filter_map(|l| l.strip_prefix("brew \"")?.strip_suffix('"'))
        .filter_map(|name| installed.real_formula(name))
        .collect();
    let stays = |name: &str| listed.contains(name);
    let mut borrowed = Vec::new();
    let mut because: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, users) in installed.kept_for_not_loaded() {
        if stays(&name) {
            continue;
        }
        text.push_str(&format!("brew {}\n", packages::rb(&name)));
        if !installed.needed_by(&name).into_iter().any(stays) {
            let users = users.join(", ");
            because.entry(users).or_default().push(name.clone());
        }
        if installed.came_along.contains(&name) {
            borrowed.push(name);
        }
    }
    for (users, names) in because {
        let verb = if users.contains(", ") {
            "need"
        } else {
            "needs"
        };
        let them = if names.len() == 1 { "it" } else { "them" };
        ui::note(&format!(
            "kept because {users} {verb} {them}: {}",
            names.join(", ")
        ));
    }
    borrowed
}

fn not_loaded_line(installed: &packages::Installed, line: &str) -> bool {
    installed.not_loaded.iter().any(|full| {
        let short = full.rsplit('/').next().unwrap_or(full);
        [full, short]
            .iter()
            .any(|name| line == format!("brew {}", packages::rb(name)))
    })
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

fn show_found(found: &Preview, count: usize, alone: bool) {
    if count == 0 {
        ui::note(if alone {
            "there is no other package to remove"
        } else {
            "every package is in the repo"
        });
        ui::note("only brew cleanup runs, which deletes old versions and the download cache");
        return;
    }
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

fn zap_notes(ctx: &Ctx, groups: &Groups) -> Result<()> {
    let casks: Vec<String> = groups
        .iter()
        .filter(|(kind, _)| kind == "casks")
        .flat_map(|(_, names)| names.clone())
        .collect();
    if casks.is_empty() {
        return Ok(());
    }
    ui::note("--zap also lets Homebrew delete the leftovers that these casks list, outside the home folder as well");
    crate::prune::warn_before_zap(ctx, &casks)
}

fn preview_only(zap: bool, count: usize) -> i32 {
    ui::blank();
    ui::hint(
        if zap {
            "heimr prune --zap --yes"
        } else {
            "heimr prune --yes"
        },
        if count == 0 {
            "runs brew cleanup"
        } else {
            "removes what is listed above"
        },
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
    borrowed: Vec<String>,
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
            brew_failure(&format!("{}\n{}", out.stderr, out.stdout_str()))
        };
        Ok(Preview {
            groups,
            cleanup,
            answered,
            why,
        })
    }

    fn found(&self) -> Result<Preview> {
        let found = self.preview()?;
        if !found.answered {
            bail!(
                "brew bundle cleanup failed, so heimr cannot determine what is left to remove{}",
                if found.why.is_empty() {
                    String::new()
                } else {
                    format!(": {}", found.why)
                }
            );
        }
        Ok(found)
    }

    fn forget(&self) {
        let _ = self.ctx.sys.remove(&self.file);
    }

    fn remove(&self, found: Preview, stopped: Stopped) -> Result<i32> {
        let ctx = self.ctx;
        let (apps, names) = split_apps(&found.groups);
        let items: Vec<runner::Item> = names
            .iter()
            .map(|n| runner::Item::new(n, n.rsplit('/').next().unwrap_or(n), ""))
            .collect();
        let args = self.removal_args(!apps.is_empty());
        let trusted = keep_trust(ctx, &names).inspect_err(|_| self.forget())?;
        let (outcome, mut reported) = if !names.is_empty() || found.cleanup {
            let rights =
                has_casks(&found.groups).then(|| runner::Rights::ask(ctx, root_reason(&[])));
            let held = rights.as_ref().is_some_and(runner::Rights::held);
            let (o, first) = self.remove_packages(&args, &items, held);
            self.give_back();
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
            restore_trust(ctx, before, Some(&tried)).map_or(0, |t| t.kept)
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
            stopped,
        };
        Ok(removed.report(ctx, trusted.as_deref()))
    }

    fn give_back(&self) {
        if self.borrowed.is_empty() {
            return;
        }
        let mut args = vec!["tab", "--no-installed-on-request", "--formula"];
        args.extend(self.borrowed.iter().map(String::as_str));
        let marked = self.ctx.sys.run_env("brew", &args, &runner::BREW_ENV);
        if !marked.is_ok_and(|o| o.ok()) {
            ui::note(&format!(
                "Homebrew now counts these as installed on request: {}; brew {} takes that back",
                self.borrowed.join(", "),
                args.join(" ")
            ));
        }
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
                "brew bundle cleanup did not answer afterwards, so heimr cannot determine what has been removed",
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
    stopped: Stopped,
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
            let restored = restore_trust(ctx, before, removed.as_ref());
            if restored.is_some() {
                let _ = ctx.sys.remove(&trust_path(ctx));
            }
            let mut trust = restored.unwrap_or_default();
            trust.kept += self.kept;
            trust.show();
        }
        self.stopped
            .note_left(|service| self.left.iter().any(|n| crate::prune::short(n) == service));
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
                Mark::Warn,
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
        } else if !skipped.is_empty() {
            2
        } else {
            0
        }
    }
}

fn trust_path(ctx: &Ctx) -> PathBuf {
    ctx.state_path.with_extension("trust")
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct KeptTrust {
    trusted: Vec<(String, String)>,
    #[serde(default)]
    removing: Vec<String>,
}

fn kept_trust(ctx: &Ctx) -> Option<KeptTrust> {
    let bytes = ctx.sys.read(&trust_path(ctx)).ok()??;
    let only_trusted = |_| {
        serde_json::from_slice(&bytes).map(|trusted| KeptTrust {
            trusted,
            removing: Vec::new(),
        })
    };
    serde_json::from_slice(&bytes).or_else(only_trusted).ok()
}

fn removed_since(ctx: &Ctx, kept: &KeptTrust) -> Option<HashSet<String>> {
    let mut gone = HashSet::new();
    for flag in ["--formula", "--cask"] {
        let named: Vec<(&String, &str)> = kept
            .trusted
            .iter()
            .filter(|(kind, _)| kind == flag)
            .map(|(_, name)| (name, name.rsplit('/').next().unwrap_or(name)))
            .filter(|(name, item)| {
                let same = |r: &String| r == *name || r.rsplit('/').next() == Some(*item);
                kept.removing.iter().any(same)
            })
            .collect();
        if named.is_empty() {
            continue;
        }
        let list = ctx
            .sys
            .run_env("brew", &["list", flag], &runner::BREW_ENV)
            .ok()
            .filter(|o| o.ok())?
            .stdout_str();
        let there: HashSet<&str> = list.split_whitespace().collect();
        let left = named.iter().filter(|(_, item)| !there.contains(item));
        gone.extend(left.map(|(name, _)| name.to_string()));
    }
    Some(gone)
}

fn keep_trust(ctx: &Ctx, names: &[String]) -> Result<Option<Vec<(String, String)>>> {
    let Some(mut trusted) = trusted_entries(ctx) else {
        return Ok(None);
    };
    let earlier = kept_trust(ctx).unwrap_or_default();
    for entry in earlier.trusted {
        if !trusted.contains(&entry) {
            trusted.push(entry);
        }
    }
    if !trusted.is_empty() {
        let mut removing = earlier.removing;
        removing.extend_from_slice(names);
        let kept = KeptTrust { trusted, removing };
        let text = serde_json::to_vec(&kept)?;
        ctx.sys.write(&trust_path(ctx), &text, Some(0o600))?;
        trusted = kept.trusted;
    }
    Ok(Some(trusted))
}

pub fn recover_trust(ctx: &Ctx) {
    let Some(before) = kept_trust(ctx) else {
        return;
    };
    let Some(gone) = removed_since(ctx, &before) else {
        return;
    };
    let Some(mut trust) = restore_trust(ctx, &before.trusted, Some(&gone)) else {
        return;
    };
    let _ = ctx.sys.remove(&trust_path(ctx));
    let kept = std::mem::take(&mut trust.kept);
    if kept > 0 {
        ui::note(&format!(
            "an earlier heimr prune was interrupted, so heimr restored Homebrew's trust in {}",
            n(kept, "entry", "entries")
        ));
    }
    trust.show();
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
                let remote = t["remote"].as_str().unwrap_or_default();
                Some((name, remote.to_string()))
            })
            .collect(),
    )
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
    unnamed: Vec<(String, String)>,
}

fn restore_trust(
    ctx: &Ctx,
    before: &[(String, String)],
    removed: Option<&HashSet<String>>,
) -> Option<Trust> {
    let mut trust = Trust::default();
    let now = trusted_entries(ctx)?;
    let lost: Vec<&(String, String)> = before.iter().filter(|e| !now.contains(e)).collect();
    if lost.is_empty() {
        return Some(trust);
    }
    let taps = tapped(ctx);
    for (flag, entry) in lost {
        let by_address = flag != "--tap" && remote_like(entry);
        let name = match &taps {
            None if by_address => {
                trust.unnamed.push((flag.clone(), entry.clone()));
                continue;
            }
            Some(taps) if by_address => name_in_tap(taps, entry),
            _ => Some(entry.clone()),
        };
        let removed_now = removed.is_some_and(|r| r.contains(entry));
        let back = |name: &String| !removed_now && restorable(taps.as_deref(), flag, name, removed);
        let Some(name) = name.filter(back) else {
            trust.gone.push(entry.clone());
            continue;
        };
        let ok = ctx
            .sys
            .run_env("brew", &["trust", flag, &name], &runner::BREW_ENV)
            .map(|o| o.ok())
            .unwrap_or(false);
        if ok {
            trust.kept += 1;
        } else {
            trust.lost.push((flag.clone(), name));
        }
    }
    Some(trust)
}

fn name_in_tap(taps: &[(String, String)], entry: &str) -> Option<String> {
    let (place, item) = entry.rsplit_once('/')?;
    let (tap, _) = taps.iter().find(|(_, remote)| same_place(remote, place))?;
    Some(format!("{tap}/{item}"))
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
        taps.iter().any(|(_, remote)| remote_key(remote) == key)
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
        for (flag, name) in &self.unnamed {
            let item = name.rsplit('/').next().unwrap_or(name);
            ui::note(&format!(
                "Homebrew no longer trusts {name}; brew trust does not take names that contain a tap URL or path, but brew trust {flag} <user>/<tap>/{item} trusts it again"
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

pub(crate) fn brew_failure(text: &str) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let advice = lines.iter().find(|l| l.starts_with("Run `brew trust "));
    lines
        .iter()
        .find_map(|l| l.strip_prefix("Error:"))
        .map(|l| match advice {
            Some(advice) => format!("{} {advice}", l.trim()),
            None => l.trim().to_string(),
        })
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
        if t.starts_with("Would ") && app_store_id(t).is_none() {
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
