use super::*;
use crate::agent::without_credentials;
use crate::areas::packages::PackageKind;
use crate::system::System;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

type Run = (Vec<String>, Vec<runner::Item>, runner::Outcome);

type Planned = (String, runner::Item);

#[derive(Default)]
pub(super) struct Ran {
    pub(super) runs: Vec<Run>,
    pub(super) not_run: Vec<String>,
    pub(super) refused: Option<String>,
    pub(super) waited: Vec<String>,
    pub(super) store_blocked: Vec<String>,
    pub(super) settled: Option<(String, String)>,
}

#[derive(Clone, Copy)]
pub(super) struct RunSettings<'a> {
    pub(super) tools: &'a crate::newer::Found,
    pub(super) no_quit: bool,
    pub(super) rooted: bool,
    pub(super) dependents: bool,
}

pub(super) fn upgrade_runs(
    ctx: &Ctx,
    rows: &[&Row],
    deps: &[String],
    settings: RunSettings<'_>,
    root_ids: &HashSet<String>,
) -> Result<Ran> {
    let mut run = Upgrades {
        ctx,
        rows,
        settings,
        root_ids,
        brew_env: brew_env(settings.dependents),
        ran: Ran::default(),
    };
    run.formulae(deps)?;
    run.casks()?;
    run.rust()?;
    run.cargo()?;
    run.ran.runs.extend(run_tools(ctx, rows, settings.tools));
    run.app_store()?;
    Ok(run.ran)
}

struct Upgrades<'a> {
    ctx: &'a Ctx<'a>,
    rows: &'a [&'a Row],
    settings: RunSettings<'a>,
    root_ids: &'a HashSet<String>,
    brew_env: Vec<(&'static str, &'static str)>,
    ran: Ran,
}

#[derive(Default)]
struct SelfSource {
    args: Vec<String>,
    env: Vec<(String, String)>,
    checked: Option<PathBuf>,
    older: Option<String>,
}

#[derive(Default, PartialEq)]
struct CargoArgs {
    options: Vec<String>,
    programs: Vec<String>,
}

type CargoGroup = (CargoArgs, Vec<String>, Vec<runner::Item>);

impl Upgrades<'_> {
    fn of(&self, pick: &dyn Fn(&EntryId) -> bool) -> (Vec<String>, Vec<runner::Item>) {
        self.rows
            .iter()
            .filter(|r| pick(&r.entry.id))
            .map(|r| {
                let mut item = runner::Item::new(&brew_name(r), &shown_name(r), &available_of(r));
                if let Some(v) = r.entry.versions.as_ref() {
                    item.target = v.available.clone();
                }
                if r.entry.id.package_of(PackageKind::Mas).is_some() {
                    item.names.push(shown_name(r));
                }
                (r.entry.id.to_string(), item)
            })
            .unzip()
    }

    fn brew(
        &mut self,
        title: &str,
        args: &[&str],
        planned: (Vec<String>, Vec<runner::Item>),
        rooted: bool,
    ) -> Result<()> {
        let (ids, items) = planned;
        let o = runner::run(
            self.ctx,
            &runner::Job {
                tag: "upgrade",
                title,
                tool: runner::Tool::Brew,
                cmd: "brew",
                args,
                env: &self.brew_env,
                items: &items,
                keep_root: rooted || self.settings.rooted,
            },
        )?;
        self.ran.runs.push((ids, items, o));
        Ok(())
    }

    fn formulae(&mut self, deps: &[String]) -> Result<()> {
        let (mut ids, mut items) = self.of(&|id| id.package_of(PackageKind::Formula).is_some());
        for d in deps {
            let mut item = runner::Item::new(d, d.rsplit('/').next().unwrap_or(d), "");
            item.quiet = true;
            items.push(item);
            ids.push(format!("dependency/{d}"));
        }
        if items.is_empty() {
            return Ok(());
        }
        let keys = item_keys(&items);
        let mut args = vec!["upgrade", "--formula"];
        args.extend(keys.iter().map(String::as_str));
        self.brew("Formulae", &args, (ids, items), false)
    }

    fn casks(&mut self) -> Result<()> {
        let (ids, items) = self.of(&|id| id.package_of(PackageKind::Cask).is_some());
        let rooted = self.settings.rooted;
        let (installers, plain): (Vec<Planned>, Vec<Planned>) = ids
            .into_iter()
            .zip(items)
            .partition(|(id, _)| !rooted && self.root_ids.contains(id));
        self.cask_run(plain, false)?;
        if installers.is_empty() {
            return Ok(());
        }
        let names: Vec<&str> = installers.iter().map(|(_, i)| i.label.as_str()).collect();
        let rights = runner::Rights::ask(
            self.ctx,
            &format!(
                "updating {} {} administrator rights",
                names.join(", "),
                if names.len() == 1 { "needs" } else { "need" }
            ),
        );
        if !rights.held() {
            self.wait_for_rights(installers);
            return Ok(());
        }
        self.cask_run(installers, true)
    }

    fn cask_run(&mut self, planned: Vec<Planned>, rooted: bool) -> Result<()> {
        if planned.is_empty() {
            return Ok(());
        }
        let (ids, items): (Vec<String>, Vec<runner::Item>) = planned.into_iter().unzip();
        let keys = item_keys(&items);
        let mut args = vec!["upgrade", "--cask"];
        if self.settings.no_quit {
            args.push("--no-quit");
        }
        args.extend(keys.iter().map(String::as_str));
        self.brew("Casks", &args, (ids, items), rooted)
    }

    fn wait_for_rights(&mut self, planned: Vec<Planned>) {
        let names: Vec<&str> = planned.iter().map(|(_, i)| i.label.as_str()).collect();
        ui::note(&format!(
            "left out because {} a password: {}; run heimr upgrade in a terminal to enter it",
            if names.len() == 1 {
                "it needs"
            } else {
                "they need"
            },
            names.join(", ")
        ));
        self.ran
            .waited
            .extend(planned.into_iter().map(|(id, _)| id));
    }

    fn rust(&mut self) -> Result<()> {
        let (ids, items) = self.of(&|id| matches!(id, EntryId::Toolchain(_)));
        let (selves, toolchains): (Vec<Planned>, Vec<Planned>) = ids
            .into_iter()
            .zip(items)
            .partition(|(id, _)| id == "rustup/rustup");
        if !toolchains.is_empty() {
            let (ids, items): (Vec<String>, Vec<runner::Item>) = toolchains.into_iter().unzip();
            let mut args = vec!["update", "--no-self-update"];
            args.extend(items.iter().map(|i| i.key.as_str()));
            let o = runner::run(
                self.ctx,
                &runner::Job {
                    tag: "upgrade",
                    title: "Rust",
                    tool: runner::Tool::Rustup,
                    cmd: "rustup",
                    args: &args,
                    env: &[],
                    items: &items,
                    keep_root: false,
                },
            )?;
            self.ran.runs.push((ids, items, o));
        }
        if !selves.is_empty() {
            let (ids, items): (Vec<String>, Vec<runner::Item>) = selves.into_iter().unzip();
            let o = runner::run(
                self.ctx,
                &runner::Job {
                    tag: "upgrade",
                    title: "rustup",
                    tool: runner::Tool::Rustup,
                    cmd: "rustup",
                    args: &["self", "update"],
                    env: &[],
                    items: &items,
                    keep_root: false,
                },
            )?;
            self.ran.runs.push((ids, items, o));
        }
        Ok(())
    }

    fn cargo(&mut self) -> Result<()> {
        let (ids, items) = self.of(&|id| id.package_of(PackageKind::Cargo).is_some());
        let installs = packages::cargo_installs(self.ctx.sys);
        let (groups, me) = cargo_groups(self.ctx.sys, &installs, ids, items);
        for (mut group, ids, items) in groups {
            let mut o = self.crates(&group, &items)?;
            for _ in 0..group.programs.len() {
                let Some(features) = more_features(&o, &items[0]) else {
                    break;
                };
                group.options.extend(["--features".to_string(), features]);
                o = self.crates(&group, &items)?;
            }
            if lost_program(&o) && !group.programs.is_empty() {
                ui::note(&format!(
                    "{} no longer has a program that was chosen here, so heimr installs all of its programs",
                    items[0].label
                ));
                group.programs.clear();
                o = self.crates(&group, &items)?;
            }
            added_programs(self.ctx.sys, &installs, &items);
            self.ran.runs.push((ids, items, o));
        }
        match me.filter(|_| heimr_updatable(&installs)) {
            Some((id, item)) => self.heimr(id, item, &installs),
            None => Ok(()),
        }
    }

    fn crates(&self, wanted: &CargoArgs, items: &[runner::Item]) -> Result<runner::Outcome> {
        let mut args: Vec<String> = vec!["install".into(), "--locked".into()];
        args.extend(wanted.options.iter().cloned());
        for program in &wanted.programs {
            args.extend(["--bin".to_string(), program.clone()]);
        }
        args.extend(items.iter().map(exact_crate));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let o = runner::run(
            self.ctx,
            &runner::Job {
                tag: "upgrade",
                title: "Cargo",
                tool: runner::Tool::Cargo,
                cmd: "cargo",
                args: &args,
                env: &[],
                items,
                keep_root: false,
            },
        );
        or_without_cargo(o, items.len())
    }

    fn heimr(
        &mut self,
        id: String,
        mut item: runner::Item,
        installs: &[packages::CargoInstall],
    ) -> Result<()> {
        let install = installs.iter().find(|i| i.name == "heimr");
        let source = match install {
            Some(i) => self.heimr_source(i),
            None => Some(SelfSource::default()),
        };
        let Some(source) = source else {
            self.ran.not_run.push(id);
            return Ok(());
        };
        if let Some(version) = &source.older {
            item.version = version.clone();
            self.ran.settled = Some((id.clone(), version.clone()));
        }
        let mut args: Vec<String> = vec!["install".into()];
        args.extend(source.args);
        args.push("--locked".into());
        args.extend(install.map(|i| i.options.clone()).unwrap_or_default());
        item.key = "heimr".into();
        args.push(match install.map(|i| &i.source) {
            Some(packages::CargoSource::Registry) => exact_crate(&item),
            _ => "heimr".into(),
        });
        item.names = vec!["heimr".into()];
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let env: Vec<(&str, &str)> = source
            .env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let items = vec![item];
        let o = runner::run(
            self.ctx,
            &runner::Job {
                tag: "upgrade",
                title: "heimr",
                tool: runner::Tool::Cargo,
                cmd: "cargo",
                args: &args,
                env: &env,
                items: &items,
                keep_root: false,
            },
        );
        if let Some(dir) = &source.checked {
            release::clean(self.ctx, dir);
        }
        let o = or_without_cargo(o, items.len())?;
        self.ran.runs.push((vec![id], items, o));
        Ok(())
    }

    fn heimr_source(&mut self, install: &packages::CargoInstall) -> Option<SelfSource> {
        let packages::CargoSource::Git {
            url,
            reference,
            rev,
        } = &install.source
        else {
            return Some(SelfSource::default());
        };
        if let Some((_, branch)) = reference.as_ref().filter(|(kind, _)| kind == "branch") {
            let wanted = release::Wanted::Branch {
                name: branch,
                since: rev,
            };
            return self.verified(url, wanted, vec!["--branch".into(), branch.clone()]);
        }
        let spinner = ui::Spinner::start("asking the heimr repository for its newest release");
        let found = packages::release_tags(self.ctx.sys, url);
        spinner.stop();
        let Some(tags) = found else {
            return self.refuse(format!("{url} did not answer"));
        };
        if tags.is_empty() && reference.is_none() {
            return self.verified(url, release::Wanted::Default { since: rev }, Vec::new());
        }
        let newer: Vec<String> = tags
            .into_iter()
            .filter(|(version, _)| packages::older(&install.version, version) == Some(true))
            .map(|(_, tag)| tag)
            .take(5)
            .collect();
        if newer.is_empty() {
            return self.refuse(format!("the releases of {url} changed since the plan"));
        }
        self.newest_signed(url, rev, &newer)
    }

    fn newest_signed(&mut self, url: &str, rev: &str, tags: &[String]) -> Option<SelfSource> {
        let mut first: Option<String> = None;
        for tag in tags {
            let wanted = release::Wanted::Tag {
                name: tag,
                since: rev,
            };
            match self.signed_source(url, &wanted, vec!["--tag".into(), tag.clone()]) {
                Ok(mut source) => {
                    if let Some(why) = &first {
                        source.older = Some(tag.trim_start_matches('v').to_string());
                        ui::warn(&format!(
                            "{why}; heimr takes {tag}, the newest release that passes the check"
                        ));
                    }
                    return Some(source);
                }
                Err(why) => {
                    first.get_or_insert(why);
                }
            }
        }
        let why = first.unwrap_or_default();
        ui::warn(&format!("heimr itself was not updated: {why}"));
        self.ran.refused = Some(why);
        None
    }

    fn verified(
        &mut self,
        url: &str,
        wanted: release::Wanted,
        more: Vec<String>,
    ) -> Option<SelfSource> {
        match self.signed_source(url, &wanted, more) {
            Ok(source) => Some(source),
            Err(why) => {
                ui::warn(&format!("heimr itself was not updated: {why}"));
                self.ran.refused = Some(why);
                None
            }
        }
    }

    fn signed_source(
        &self,
        url: &str,
        wanted: &release::Wanted,
        more: Vec<String>,
    ) -> std::result::Result<SelfSource, String> {
        let spinner = ui::Spinner::start("checking the signature of the new heimr");
        let found = release::fetch_verified(self.ctx, url, wanted);
        spinner.stop();
        let dir = found.map_err(|e| without_credentials(&format!("{e:#}")))?;
        let mut env = packages::git_env();
        env.extend(release::redirect(url, &dir));
        let mut args = vec!["--git".to_string(), url.to_string()];
        args.extend(more);
        Ok(SelfSource {
            args,
            env,
            checked: Some(dir),
            older: None,
        })
    }

    fn refuse(&mut self, why: String) -> Option<SelfSource> {
        let why = without_credentials(&why);
        ui::warn(&format!("{why}, so heimr itself was not updated"));
        self.ran.refused = Some(why);
        None
    }

    fn app_store(&mut self) -> Result<()> {
        let (ids, items) = self.of(&|id| id.package_of(PackageKind::Mas).is_some());
        if items.is_empty() {
            return Ok(());
        }
        let planned: Vec<Planned> = ids.into_iter().zip(items).collect();
        if let Err(why) = runner::mas_for_root(self.ctx) {
            ui::warn(&why);
            let ids: Vec<String> = planned.into_iter().map(|(id, _)| id).collect();
            self.ran.waited.extend(ids.iter().cloned());
            self.ran.store_blocked.extend(ids);
            return Ok(());
        }
        let names: Vec<String> = planned.iter().map(|(_, i)| i.label.clone()).collect();
        let rights = runner::Rights::ask(
            self.ctx,
            &format!(
                "updating {} from the App Store needs administrator rights",
                crate::agent::listing(&names)
            ),
        );
        if !rights.held() {
            self.wait_for_rights(planned);
            return Ok(());
        }
        let (ids, items): (Vec<String>, Vec<runner::Item>) = planned.into_iter().unzip();
        let first = mas_update(self.ctx, &items)?;
        let o = store_again(self.ctx, first, &items)?;
        drop(rights);
        for e in &o.errors {
            ui::mark(
                Mark::Fail,
                &format!("{}: {e}", runner::Tool::AppStore.name()),
            );
        }
        self.ran.runs.push((ids, items, o));
        Ok(())
    }
}

fn mas_update(ctx: &Ctx, items: &[runner::Item]) -> Result<runner::Outcome> {
    let mas = runner::mas_for_root(ctx).map_err(anyhow::Error::msg)?;
    let keys = item_keys(items);
    let mut args = vec!["-n", mas.as_str(), "update"];
    args.extend(keys.iter().map(String::as_str));
    runner::run_holding_errors(
        ctx,
        &runner::Job {
            tag: "upgrade",
            title: "App Store",
            tool: runner::Tool::AppStore,
            cmd: runner::SUDO,
            args: &args,
            env: &[],
            items,
            keep_root: true,
        },
    )
}

fn store_again(
    ctx: &Ctx,
    mut o: runner::Outcome,
    items: &[runner::Item],
) -> Result<runner::Outcome> {
    let again: Vec<usize> = (0..items.len()).filter(|&i| !o.reported[i]).collect();
    let signed_out = o.errors.iter().any(|e| packages::says_signed_out(e));
    if again.is_empty() || signed_out {
        return Ok(o);
    }
    let retry: Vec<runner::Item> = again.iter().map(|&i| items[i].clone()).collect();
    let names: Vec<&str> = retry.iter().map(|i| i.label.as_str()).collect();
    ui::progress(&format!(
        "{} did not update; heimr tries once more",
        names.join(", ")
    ));
    let second = mas_update(ctx, &retry)?;
    for (j, &i) in again.iter().enumerate() {
        o.reported[i] = second.reported[j];
        o.failed[i] = second.failed[j];
    }
    o.errors
        .retain(|e| runner::adam_id(e).is_none_or(|id| retry.iter().all(|r| r.key != id)));
    for e in second.errors {
        if !o.errors.contains(&e) {
            o.errors.push(e);
        }
    }
    if second.code != 0 || o.errors.is_empty() {
        o.code = second.code;
    }
    Ok(o)
}

fn brew_env(dependents: bool) -> Vec<(&'static str, &'static str)> {
    let mut env: Vec<(&str, &str)> = runner::BREW_ENV
        .iter()
        .copied()
        .chain([("HOMEBREW_NO_AUTO_UPDATE", "1")])
        .collect();
    if !dependents {
        env.push(("HOMEBREW_NO_INSTALLED_DEPENDENTS_CHECK", "1"));
    }
    env
}

fn exact_crate(item: &runner::Item) -> String {
    if item.target.is_empty() {
        item.key.clone()
    } else {
        format!("{}@{}", item.key, item.target)
    }
}

fn item_keys(items: &[runner::Item]) -> Vec<String> {
    items.iter().map(|i| i.key.clone()).collect()
}

fn lost_program(o: &runner::Outcome) -> bool {
    o.code != 0 && o.errors.iter().any(|e| e.starts_with(runner::NO_PROGRAM))
}

fn more_features(o: &runner::Outcome, item: &runner::Item) -> Option<String> {
    if o.code == 0 {
        return None;
    }
    let (program, features) = o.errors.iter().find_map(|e| runner::features_needed(e))?;
    let one = features.len() == 1;
    ui::note(&format!(
        "{program} now needs the {} {}, so heimr installs {} {} with {}",
        if one { "feature" } else { "features" },
        features.join(", "),
        item.label,
        item.target,
        if one { "it" } else { "them" }
    ));
    Some(features.join(","))
}

fn added_programs(sys: &dyn System, before: &[packages::CargoInstall], items: &[runner::Item]) {
    let after = packages::cargo_installs(sys);
    for item in items {
        let named = |i: &&packages::CargoInstall| i.name == item.key;
        let (Some(old), Some(now)) = (before.iter().find(named), after.iter().find(named)) else {
            continue;
        };
        let mut new = now.programs.clone();
        new.retain(|p| !old.programs.contains(p));
        if old.programs.is_empty() || new.is_empty() {
            continue;
        }
        let flags: Vec<String> = new.iter().map(|p| format!("--bin {p}")).collect();
        ui::note(&format!(
            "cargo also installed {}, which {} did not have here before; cargo uninstall {}@{} {} removes {}",
            crate::agent::listing(&new),
            item.label,
            now.name,
            now.version,
            flags.join(" "),
            if new.len() == 1 { "it" } else { "them" }
        ));
    }
}

fn cargo_groups(
    sys: &dyn System,
    installs: &[packages::CargoInstall],
    ids: Vec<String>,
    items: Vec<runner::Item>,
) -> (Vec<CargoGroup>, Option<Planned>) {
    let mut groups: Vec<CargoGroup> = Vec::new();
    let mut me: Option<Planned> = None;
    for (id, mut item) in ids.into_iter().zip(items) {
        if id == "cargo/heimr" {
            me = Some((id, item));
            continue;
        }
        let install = installs
            .iter()
            .find(|i| packages::same_package(PackageKind::Cargo, &i.name, &item.key));
        if let Some(i) = install {
            item.key.clone_from(&i.name);
            if !item.names.contains(&i.name) {
                item.names.push(i.name.clone());
            }
        }
        let wanted = install
            .map(|i| CargoArgs {
                options: i.options.clone(),
                programs: packages::chosen_programs(sys, i),
            })
            .unwrap_or_default();
        match groups.iter_mut().find(|(w, _, _)| *w == wanted) {
            Some((_, g_ids, g_items)) => {
                g_ids.push(id);
                g_items.push(item);
            }
            None => groups.push((wanted, vec![id], vec![item])),
        }
    }
    (groups, me)
}

fn heimr_updatable(installs: &[packages::CargoInstall]) -> bool {
    installs.iter().any(|i| {
        i.name == "heimr"
            && matches!(
                i.source,
                packages::CargoSource::Git { .. } | packages::CargoSource::Registry
            )
    })
}

fn short_rev(rev: &str) -> String {
    rev.chars().take(7).collect()
}

fn toolchain_label(name: &str) -> String {
    if name == "rustup" {
        return "rustup".into();
    }
    let channel = ["-aarch64-", "-x86_64-"]
        .iter()
        .find_map(|host| name.find(host).map(|at| &name[..at]))
        .unwrap_or(name);
    format!("Rust {channel}")
}

pub(super) fn add_rustup(
    ctx: &Ctx,
    rows: &mut Vec<Row>,
    wanted: &dyn Fn(&Entry) -> bool,
) -> Vec<String> {
    if !ctx.sys.run("rustup", &["--version"]).is_ok_and(|o| o.ok()) {
        return Vec::new();
    }
    let channels = installed_channels(ctx);
    if !channels
        .iter()
        .map(String::as_str)
        .chain(["rustup"])
        .any(|n| wanted(&toolchain_entry(n)))
    {
        return Vec::new();
    }
    let spinner = ui::Spinner::start("asking rustup for newer Rust toolchains");
    let found = packages::rustup_check(ctx.sys);
    spinner.stop();
    match found {
        Ok(list) => {
            rows.extend(checked_rows(list, wanted));
            Vec::new()
        }
        Err(why) => {
            ui::warn(&format!(
                "rustup did not answer, so the Rust toolchains are left out: {why:#}"
            ));
            let mut unchecked = Vec::new();
            for name in &channels {
                let e = toolchain_entry(name);
                if wanted(&e) {
                    unchecked.push(e.id.to_string());
                    rows.push(Row {
                        entry: e,
                        status: Status::InSync,
                    });
                }
            }
            unchecked
        }
    }
}

fn checked_rows(list: Vec<packages::Toolchain>, wanted: &dyn Fn(&Entry) -> bool) -> Vec<Row> {
    list.into_iter()
        .filter_map(|t| {
            let e = toolchain_entry(&t.name);
            if !wanted(&e) {
                return None;
            }
            let versions = crate::model::Versions {
                outdated: t.available.is_some(),
                available: t.available.clone().unwrap_or_else(|| t.installed.clone()),
                installed: t.installed,
                ..Default::default()
            };
            Some(Row {
                entry: Entry {
                    versions: Some(versions),
                    ..e
                },
                status: Status::InSync,
            })
        })
        .collect()
}

fn toolchain_entry(name: &str) -> Entry {
    Entry {
        id: EntryId::Toolchain(name.to_string()),
        label: toolchain_label(name),
        display: None,
        repo: None,
        mac: Some(Val::Present),
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

fn installed_channels(ctx: &Ctx) -> Vec<String> {
    ctx.sys
        .run("rustup", &["toolchain", "list"])
        .ok()
        .filter(|o| o.ok())
        .map(|o| o.stdout_str())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|n| {
            ["stable", "beta", "nightly"]
                .iter()
                .any(|c| n.starts_with(c))
                || minor_channel(n)
        })
        .map(String::from)
        .collect()
}

fn minor_channel(name: &str) -> bool {
    let version = name.split('-').next().unwrap_or_default();
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

pub(super) fn release_of(version: &str) -> &str {
    version
        .split(['-', '_', ',', ' '])
        .next()
        .unwrap_or(version)
}

pub(super) enum RustFrom {
    Rustup {
        toolchain: Option<String>,
        overridden: Option<String>,
    },
    Brew(Option<crate::model::Versions>),
    Other(String),
}

pub(super) fn rust_from(ctx: &Ctx) -> RustFrom {
    let Some(path) = packages::rustc_path(ctx.sys) else {
        return RustFrom::Other(String::new());
    };
    let real = ctx.sys.resolve(Path::new(&path));
    let name = real
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if matches!(name.as_str(), "rustup" | "rustup-init")
        || Path::new(&path) == ctx.sys.cargo_home().join("bin/rustc")
    {
        let active = packages::active_toolchain(ctx.sys);
        return RustFrom::Rustup {
            toolchain: active.as_ref().map(|a| a.name.clone()),
            overridden: active.and_then(|a| a.overridden),
        };
    }
    if real.to_string_lossy().contains("/Cellar/rust/") {
        return RustFrom::Brew(packages::installed_formula(ctx.sys, "rust"));
    }
    RustFrom::Other(path)
}

fn source_id(from: &RustFrom) -> Option<String> {
    match from {
        RustFrom::Rustup {
            toolchain: Some(t), ..
        } => Some(format!("rustup/{t}")),
        RustFrom::Brew(_) => Some("formula/rust".into()),
        _ => None,
    }
}

fn provides(from: &RustFrom, id: &str) -> bool {
    source_id(from).is_some_and(|s| s == id)
}

fn rust_after(
    ctx: &Ctx,
    sel: &[&Row],
    deps: &[String],
    from: &RustFrom,
) -> Option<(String, String)> {
    let active = release_of(&packages::rustc_version(ctx.sys)?).to_string();
    let mut offered: Vec<&str> = sel
        .iter()
        .filter(|r| provides(from, &r.entry.id.to_string()))
        .filter_map(|r| r.entry.versions.as_ref().map(|v| v.available.as_str()))
        .collect();
    if let RustFrom::Brew(Some(v)) = from {
        if v.outdated && !v.held && deps.iter().any(|d| d == "rust") {
            offered.push(&v.available);
        }
    }
    let mut after = active.clone();
    for v in offered {
        if packages::older(&after, release_of(v)) == Some(true) {
            after = release_of(v).to_string();
        }
    }
    Some((active, after))
}

pub(super) struct Blocked {
    pub(super) id: String,
    pub(super) why: String,
    pub(super) needs: String,
}

pub(super) fn rust_blocked(
    ctx: &Ctx,
    sel: &[&Row],
    deps: &[String],
) -> (Vec<Blocked>, Option<RustFrom>) {
    let needing: Vec<&&Row> = sel
        .iter()
        .filter(|r| {
            r.entry.id.package_of(PackageKind::Cargo).is_some()
                && r.entry.versions.as_ref().is_some_and(|v| v.needs.is_some())
        })
        .collect();
    if needing.is_empty() {
        return (Vec::new(), None);
    }
    let from = rust_from(ctx);
    let Some((active, after)) = rust_after(ctx, sel, deps, &from) else {
        return (Vec::new(), Some(from));
    };
    let mut blocked = Vec::new();
    for r in needing {
        let v = r.entry.versions.as_ref().expect("filtered");
        let needs = v.needs.as_deref().unwrap_or_default();
        if packages::older(&after, needs) == Some(true) {
            blocked.push(Blocked {
                id: r.entry.id.to_string(),
                why: format!(
                    "{} {} needs Rust {needs}, and cargo uses {active} here",
                    shown_name(r),
                    v.available
                ),
                needs: needs.to_string(),
            });
        } else if packages::older(&active, needs) == Some(true) {
            ui::note(&format!(
                "Rust is updated to {after} first, because {} {} needs {needs}",
                shown_name(r),
                v.available
            ));
        }
    }
    (blocked, Some(from))
}

enum Source {
    Offers(Option<String>),
    Kept {
        at: String,
        pinned: bool,
        ignored: Option<&'static str>,
        to: Option<String>,
    },
    Unknown(String),
}

fn rust_source(ctx: &Ctx, rows: &[Row], from: &RustFrom) -> Source {
    let id = source_id(from).unwrap_or_default();
    let row = rows.iter().find(|r| r.entry.id == id.as_str());
    match from {
        RustFrom::Rustup {
            toolchain: Some(_), ..
        } => match row {
            Some(r) => match r.entry.versions.as_ref() {
                Some(v) => Source::Offers(v.outdated.then(|| v.available.clone())),
                None => Source::Unknown(String::new()),
            },
            None => match packages::rustup_check(ctx.sys) {
                Ok(list) => Source::Offers(
                    list.into_iter()
                        .find(|t| format!("rustup/{}", t.name) == id)
                        .and_then(|t| t.available),
                ),
                Err(why) => Source::Unknown(format!(": {why:#}")),
            },
        },
        RustFrom::Brew(info) => {
            let listed = ctx.desired.formulae.iter().any(|f| is_rust(f));
            let on_the_list = |d: &crate::config::Desired| d.ignore.iter().any(|i| is_rust(i));
            let ignored = (!listed && on_the_list(&ctx.desired))
                .then(|| packages::ignoring_file(ctx, &on_the_list));
            match row
                .and_then(|r| r.entry.versions.as_ref())
                .or(info.as_ref())
            {
                Some(v) if ignored.is_some() || v.held => Source::Kept {
                    at: v.installed.clone(),
                    pinned: v.held,
                    ignored,
                    to: v.outdated.then(|| v.available.clone()),
                },
                Some(v) => Source::Offers(v.outdated.then(|| v.available.clone())),
                None => Source::Unknown(String::new()),
            }
        }
        _ => Source::Offers(None),
    }
}

pub(super) fn rust_offer(
    ctx: &Ctx,
    rows: &[Row],
    blocked: &[Blocked],
    from: &RustFrom,
) -> Vec<String> {
    if blocked.is_empty() {
        return Vec::new();
    }
    let source = rust_source(ctx, rows, from);
    let offered = match &source {
        Source::Offers(Some(v)) | Source::Kept { to: Some(v), .. } => {
            Some(release_of(v).to_string())
        }
        _ => None,
    };
    let (helped, rest): (Vec<&Blocked>, Vec<&Blocked>) = blocked.iter().partition(|b| {
        offered
            .as_deref()
            .is_some_and(|o| packages::older(o, &b.needs) == Some(false))
    });
    let mut commands = Vec::new();
    if let (Some(to), false) = (&offered, helped.is_empty()) {
        if matches!(source, Source::Kept { .. }) {
            kept_rust_note(&source, to, &helped);
        } else {
            commands.push(upgrade_rust_hint(from, to, &helped));
        }
    }
    if rest.is_empty() {
        return commands;
    }
    ui::note(&blocked_text(&source, from, &rest));
    commands
}

fn kept_rust_note(source: &Source, to: &str, helped: &[&Blocked]) {
    let Source::Kept {
        at,
        pinned,
        ignored,
        ..
    } = source
    else {
        return;
    };
    let names: Vec<&str> = helped
        .iter()
        .map(|b| b.id.strip_prefix("cargo/").unwrap_or(&b.id))
        .collect();
    let (by, after) = match (pinned, ignored) {
        (true, Some(file)) => (
            format!("brew pin holds it at {at} and rust is on the ignore list in {file}"),
            "after brew unpin rust and with rust taken off the ignore list",
        ),
        (true, None) => (
            format!("brew pin holds it at {at}"),
            "after brew unpin rust",
        ),
        (false, file) => (
            format!(
                "rust is on the ignore list in {}",
                file.unwrap_or(crate::ctx::CONFIG_FILE)
            ),
            "with rust taken off the ignore list",
        ),
    };
    ui::note(&format!(
        "cargo uses Homebrew's Rust here, but {by}; {after}, heimr can upgrade it to {to} for {}",
        names.join(", ")
    ));
}

fn upgrade_rust_hint(from: &RustFrom, to: &str, helped: &[&Blocked]) -> String {
    let id = source_id(from).unwrap_or_default();
    let tools: Vec<&str> = helped.iter().map(|b| b.id.as_str()).collect();
    let command = format!("heimr upgrade {id} {}", tools.join(" "));
    let name = match from {
        RustFrom::Brew(_) => "Homebrew's Rust".to_string(),
        _ => toolchain_label(id.strip_prefix("rustup/").unwrap_or(&id)),
    };
    ui::hints(&[(
        command.clone(),
        format!(
            "upgrades {name} to {to} first, then {}",
            if helped.len() == 1 {
                "the tool"
            } else {
                "the tools"
            }
        ),
    )]);
    command
}

fn blocked_text(source: &Source, from: &RustFrom, rest: &[&Blocked]) -> String {
    let want = rest
        .iter()
        .map(|b| b.needs.as_str())
        .max_by(|a, b| packages::compare(a, b).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or_default();
    let them = if rest.len() == 1 {
        "this tool"
    } else {
        "these tools"
    };
    match (source, from) {
        (Source::Unknown(_), RustFrom::Brew(_)) => {
            "cargo uses Homebrew's Rust here, and heimr could not read which version Homebrew offers".to_string()
        }
        (Source::Unknown(why), _) => {
            format!("heimr cannot tell whether rustup offers Rust {want}{why}")
        }
        (
            _,
            RustFrom::Rustup {
                toolchain: Some(t),
                overridden: Some(why),
            },
        ) => format!(
            "cargo uses {t} here ({why}); for {them}, that setting has to name Rust {want} or newer"
        ),
        (
            _,
            RustFrom::Rustup {
                toolchain: Some(t), ..
            },
        ) => format!("rustup has no Rust {want} or newer for {t}, which cargo uses here"),
        (_, RustFrom::Rustup { toolchain: None, .. }) => {
            "rustup does not say which toolchain cargo uses, so heimr cannot offer a newer Rust"
                .to_string()
        }
        (_, RustFrom::Brew(_)) => format!(
            "cargo uses Homebrew's Rust here, and Homebrew has no Rust {want} or newer yet"
        ),
        (_, RustFrom::Other(path)) if path.is_empty() => format!(
            "heimr cannot find the rustc that cargo uses; update it to Rust {want} with the tool that installed it"
        ),
        (_, RustFrom::Other(path)) => format!(
            "cargo uses the Rust in {path} here, which heimr does not manage; update it to Rust {want} with the tool that installed it"
        ),
    }
}

pub(super) fn waiting(count: usize) -> String {
    format!(
        "{} {} for a newer Rust",
        n(count, "package", "packages"),
        if count == 1 { "waits" } else { "wait" }
    )
}

pub(super) fn rust_notes(
    ctx: &Ctx,
    rows: &[Row],
    blocked: &[Blocked],
    from: Option<&RustFrom>,
) -> Vec<String> {
    let (Some(from), false) = (from, blocked.is_empty()) else {
        return Vec::new();
    };
    let reasons: Vec<&str> = blocked.iter().map(|b| b.why.as_str()).collect();
    ui::note(&format!("left as they are: {}", reasons.join("; ")));
    rust_offer(ctx, rows, blocked, from)
}

const ASKED_AT_ONCE: usize = 8;

#[derive(Default)]
pub(super) struct Index {
    pub(super) crates: CrateIndex,
    pub(super) tools: crate::newer::Known,
}

#[derive(Default)]
pub(super) struct CrateIndex(Mutex<HashMap<String, (packages::Lookup, Option<String>)>>);

impl CrateIndex {
    fn answer(&self, name: &str) -> Option<(packages::Lookup, Option<String>)> {
        let known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.get(name).cloned()
    }

    fn ask_one(&self, sys: &dyn System, name: &str) -> bool {
        let answer = packages::cargo_latest_needs(sys, name);
        if answer.0 == packages::Lookup::Offline {
            return false;
        }
        let mut known = self.0.lock().unwrap_or_else(|e| e.into_inner());
        known.insert(name.to_string(), answer);
        true
    }

    fn ask(&self, sys: &dyn System, names: &[&str]) {
        let open: Vec<&str> = names
            .iter()
            .copied()
            .filter(|n| self.answer(n).is_none())
            .collect();
        let Some((first, rest)) = open.split_first() else {
            return;
        };
        if !self.ask_one(sys, first) {
            return;
        }
        let (next, offline) = (AtomicUsize::new(0), AtomicBool::new(false));
        let work = || {
            while !offline.load(Ordering::Relaxed) {
                let Some(name) = rest.get(next.fetch_add(1, Ordering::Relaxed)) else {
                    return;
                };
                if !self.ask_one(sys, name) {
                    offline.store(true, Ordering::Relaxed);
                }
            }
        };
        std::thread::scope(|s| {
            for _ in 0..rest.len().min(ASKED_AT_ONCE) {
                s.spawn(work);
            }
        });
    }
}

pub(super) fn add_cargo(
    ctx: &Ctx,
    rows: &mut Vec<Row>,
    index: &CrateIndex,
    wanted: &dyn Fn(&Entry) -> bool,
) -> Vec<String> {
    let installs = packages::cargo_installs(ctx.sys);
    let mut unchecked = crates_io_versions(ctx, rows, &installs, index, wanted);
    if packages::from_homebrew() {
        return unchecked;
    }
    let Some(me) = installs.iter().find(|i| i.name == "heimr") else {
        return unchecked;
    };
    let entry = heimr_entry();
    if !wanted(&entry) {
        return unchecked;
    }
    match own_versions(ctx, me) {
        SelfCheck::Newer(versions) => heimr_row(rows, entry).entry.versions = Some(versions),
        SelfCheck::Current => {}
        SelfCheck::Unanswered => {
            unchecked.push(entry.id.to_string());
            heimr_row(rows, entry);
        }
    }
    unchecked
}

fn crates_io_versions(
    ctx: &Ctx,
    rows: &mut [Row],
    installs: &[packages::CargoInstall],
    index: &CrateIndex,
    wanted: &dyn Fn(&Entry) -> bool,
) -> Vec<String> {
    let from_crates_io = |r: &Row| {
        let name = r.entry.id.package_of(PackageKind::Cargo)?;
        installs.iter().find(|x| {
            packages::same_package(PackageKind::Cargo, &x.name, name)
                && x.source == packages::CargoSource::Registry
        })
    };
    let asked: Vec<(&mut Row, &packages::CargoInstall)> = rows
        .iter_mut()
        .filter(|r| {
            r.entry.id != "cargo/heimr"
                && r.entry.mac.is_some()
                && r.entry.versions.is_none()
                && wanted(&r.entry)
        })
        .filter_map(|r| from_crates_io(r).map(|install| (r, install)))
        .collect();
    if asked.is_empty() {
        return Vec::new();
    }
    let names: Vec<&str> = asked.iter().map(|(_, i)| i.name.as_str()).collect();
    let spinner = ui::Spinner::start("asking crates.io for newer versions");
    index.ask(ctx.sys, &names);
    spinner.stop();
    let mut unchecked = Vec::new();
    for (row, install) in asked {
        match index.answer(&install.name) {
            Some((packages::Lookup::Found(latest), needs)) => {
                row.entry.versions = Some(registry_versions(install, latest, needs));
            }
            Some(_) => {}
            None => unchecked.push(row.entry.id.to_string()),
        }
    }
    if !unchecked.is_empty() {
        ui::warn("crates.io did not answer, so the tools from it are left out");
    }
    unchecked
}

fn registry_versions(
    install: &packages::CargoInstall,
    latest: String,
    needs: Option<String>,
) -> crate::model::Versions {
    crate::model::Versions {
        outdated: packages::older(&install.version, &latest) == Some(true),
        installed: install.version.clone(),
        available: latest,
        held: false,
        updates_itself: false,
        brew_pinned: false,
        needs,
        alias: None,
    }
}

fn newer(installed: String, available: String) -> crate::model::Versions {
    crate::model::Versions {
        installed,
        available,
        outdated: true,
        held: false,
        updates_itself: false,
        brew_pinned: false,
        needs: None,
        alias: None,
    }
}

fn heimr_entry() -> Entry {
    Entry {
        id: EntryId::Package(PackageKind::Cargo, "heimr".into()),
        label: "heimr itself".into(),
        display: None,
        repo: None,
        mac: Some(Val::Present),
        needs_root: false,
        note: None,
        unreadable: None,
        versions: None,
    }
}

enum SelfCheck {
    Newer(crate::model::Versions),
    Current,
    Unanswered,
}

fn own_versions(ctx: &Ctx, me: &packages::CargoInstall) -> SelfCheck {
    match &me.source {
        packages::CargoSource::Git {
            reference: Some((kind, _)),
            ..
        } if kind == "rev" => SelfCheck::Current,
        packages::CargoSource::Git {
            url,
            reference: Some((kind, branch)),
            rev,
        } if kind == "branch" => branch_head(ctx, &me.version, url, branch, rev),
        packages::CargoSource::Git {
            url,
            reference,
            rev,
        } => release_or_head(ctx, me, url, reference.as_ref(), rev),
        packages::CargoSource::Registry => newest_on_crates_io(ctx, me),
        _ => SelfCheck::Current,
    }
}

fn newest_on_crates_io(ctx: &Ctx, me: &packages::CargoInstall) -> SelfCheck {
    let spinner = ui::Spinner::start("asking crates.io for a newer heimr");
    let (found, needs) = packages::cargo_latest_needs(ctx.sys, &me.name);
    spinner.stop();
    match found {
        packages::Lookup::Found(latest) => {
            let versions = registry_versions(me, latest, needs);
            if versions.outdated {
                SelfCheck::Newer(versions)
            } else {
                SelfCheck::Current
            }
        }
        packages::Lookup::Missing => SelfCheck::Current,
        packages::Lookup::Offline => unanswered("crates.io"),
    }
}

fn unanswered(url: &str) -> SelfCheck {
    ui::warn(&format!(
        "{} did not answer, so heimr itself is left out",
        without_credentials(url)
    ));
    SelfCheck::Unanswered
}

fn branch_head(ctx: &Ctx, version: &str, url: &str, branch: &str, rev: &str) -> SelfCheck {
    let spinner = ui::Spinner::start("asking the heimr repository for a newer commit");
    let head = packages::git_head(
        ctx.sys,
        url,
        Some(&("branch".to_string(), branch.to_string())),
    );
    spinner.stop();
    match head {
        None => unanswered(url),
        Some(head) if head == rev => SelfCheck::Current,
        Some(head) => SelfCheck::Newer(newer(
            format!("{version} {}", short_rev(rev)),
            short_rev(&head),
        )),
    }
}

fn release_or_head(
    ctx: &Ctx,
    me: &packages::CargoInstall,
    url: &str,
    reference: Option<&(String, String)>,
    rev: &str,
) -> SelfCheck {
    let spinner = ui::Spinner::start("asking the heimr repository for a newer release");
    let release = packages::latest_release(ctx.sys, url);
    let head = (release == packages::Release::NoReleases && reference.is_none())
        .then(|| packages::git_head(ctx.sys, url, None))
        .flatten();
    spinner.stop();
    match release {
        packages::Release::Found { version, .. }
            if packages::older(&me.version, &version) == Some(true) =>
        {
            SelfCheck::Newer(newer(me.version.clone(), version))
        }
        packages::Release::NoReleases if reference.is_none() => match head {
            Some(head) if head != rev => SelfCheck::Newer(newer(
                format!("{} {}", me.version, short_rev(rev)),
                short_rev(&head),
            )),
            Some(_) => SelfCheck::Current,
            None => unanswered(url),
        },
        packages::Release::Unreachable => unanswered(url),
        _ => SelfCheck::Current,
    }
}

fn heimr_row(rows: &mut Vec<Row>, entry: Entry) -> &mut Row {
    let listed = rows
        .iter()
        .position(|r| r.entry.id.package_of(PackageKind::Cargo) == Some("heimr"));
    let at = listed.unwrap_or_else(|| {
        rows.push(Row {
            entry,
            status: Status::InSync,
        });
        rows.len() - 1
    });
    &mut rows[at]
}

pub(super) enum OwnCopy {
    Followed,
    Pinned(String),
    Fixed { why: String, commands: Vec<String> },
}

pub(super) fn own_copy(ctx: &Ctx) -> OwnCopy {
    let me = packages::cargo_installs(ctx.sys)
        .into_iter()
        .find(|i| i.name == "heimr");
    let commands = self_update_commands(ctx);
    let why = match me.map(|i| i.source) {
        Some(packages::CargoSource::Git { url, reference, .. }) => {
            return if reference.is_some_and(|(kind, _)| kind == "rev") {
                OwnCopy::Pinned(without_credentials(&url))
            } else {
                OwnCopy::Followed
            };
        }
        Some(packages::CargoSource::Path(dir)) => {
            unpacked_archive(ctx).unwrap_or_else(|| {
                format!("heimr is built from {}", ui::tilde(&ctx.home, Path::new(&dir)))
            })
        }
        Some(packages::CargoSource::Registry) => return OwnCopy::Followed,
        Some(packages::CargoSource::Other(source)) => {
            format!(
                "heimr was installed from {}, which heimr does not follow",
                without_credentials(&source)
            )
        }
        None => match crate::setup::copied_from(ctx) {
            Some(from) => format!(
                "heimr fleet on {from} copied it to ~/{}; heimr fleet upgrade --ssh --yes there copies a newer one",
                crate::setup::COPIED
            ),
            None if packages::from_installer(ctx.sys) => format!(
                "it sits in {} without a cargo install record, the way the installer script leaves it; run that script again for a newer one",
                ui::tilde(&ctx.home, &ctx.sys.cargo_home().join("bin"))
            ),
            None => "neither Homebrew nor cargo has a record of this copy; replace it the way it was installed".to_string(),
        },
    };
    OwnCopy::Fixed { why, commands }
}

pub fn is_checkout(ctx: &Ctx, dir: &str) -> bool {
    ctx.sys.exists(&Path::new(dir).join(".git"))
}

pub fn unpacked_archive(ctx: &Ctx) -> Option<String> {
    if packages::from_homebrew() {
        return None;
    }
    let installs = packages::cargo_installs(ctx.sys);
    let me = installs.into_iter().find(|i| i.name == "heimr")?;
    let packages::CargoSource::Path(dir) = me.source else {
        return None;
    };
    (!is_checkout(ctx, &dir)).then(|| {
        format!(
            "heimr is built from {}, which is not a Git repository; unpack a newer release and build it the same way",
            ui::tilde(&ctx.home, Path::new(&dir))
        )
    })
}

pub fn self_update_commands(ctx: &Ctx) -> Vec<String> {
    if packages::from_homebrew() {
        return vec!["brew update".into(), "brew upgrade heimr".into()];
    }
    let me = packages::cargo_installs(ctx.sys)
        .into_iter()
        .find(|i| i.name == "heimr");
    let Some(me) = me else {
        return packages::from_installer(ctx.sys)
            .then(packages::installer_command)
            .flatten()
            .into_iter()
            .collect();
    };
    let options = me.options.join(" ");
    let options = if options.is_empty() {
        String::new()
    } else {
        format!(" {options}")
    };
    match me.source {
        packages::CargoSource::Git { reference, .. }
            if reference.as_ref().is_some_and(|(kind, _)| kind == "rev") =>
        {
            Vec::new()
        }
        packages::CargoSource::Git { .. } | packages::CargoSource::Registry => {
            vec!["heimr upgrade heimr".into()]
        }
        packages::CargoSource::Path(dir) if !is_checkout(ctx, &dir) => Vec::new(),
        packages::CargoSource::Path(dir) => vec![
            format!("git -C {} pull", crate::output::shell_quote(&dir)),
            format!(
                "cargo install --path {} --locked{options}",
                crate::output::shell_quote(&dir)
            ),
        ],
        packages::CargoSource::Other(_) => Vec::new(),
    }
}

pub(super) fn add_app_store(ctx: &Ctx, rows: &mut [Row]) -> Vec<String> {
    if !rows
        .iter()
        .any(|r| r.entry.id.package_of(PackageKind::Mas).is_some() && r.entry.mac.is_some())
    {
        return Vec::new();
    }
    let spinner = ui::Spinner::start("asking the App Store for updates");
    let found = packages::app_store_updates(ctx.sys);
    spinner.stop();
    match found {
        Ok(list) => {
            for u in list {
                let id = EntryId::Package(PackageKind::Mas, u.id.to_string());
                if let Some(r) = rows.iter_mut().find(|r| r.entry.id == id) {
                    r.entry.versions = Some(newer(u.installed, u.available));
                }
            }
        }
        Err(e) => {
            ui::warn(&format!(
                "the App Store did not answer, so its apps are left out: {e:#}"
            ));
            return rows
                .iter()
                .filter(|r| {
                    r.entry.id.package_of(PackageKind::Mas).is_some() && r.entry.mac.is_some()
                })
                .map(|r| r.entry.id.to_string())
                .collect();
        }
    }
    Vec::new()
}

fn is_rust(name: &str) -> bool {
    name.rsplit('/')
        .next()
        .is_some_and(|n| n.eq_ignore_ascii_case("rust"))
}

fn or_without_cargo(o: Result<runner::Outcome>, items: usize) -> Result<runner::Outcome> {
    match o {
        Err(e) if packages::not_installed(&e) => Ok(without_cargo(items)),
        other => other,
    }
}

fn without_cargo(items: usize) -> runner::Outcome {
    let why = "cargo is not on the PATH, so nothing from it was upgraded";
    ui::warn(why);
    runner::Outcome {
        code: 127,
        reported: vec![false; items],
        failed: vec![true; items],
        needs: vec![None; items],
        asked: vec![false; items],
        errors: vec![why.to_string()],
        ..Default::default()
    }
}
