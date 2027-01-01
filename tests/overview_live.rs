use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const CONFIG: &str = "[machine.Boss]\ncontrol = true\n\n[machine.T]\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\nheadless = false\n\n[defaults.\"dev.heimr.overviewtest\"]\nk = 1\n";

struct World {
    dir: PathBuf,
}

impl World {
    fn new(name: &str, projects: &[&str]) -> World {
        let dir =
            std::env::temp_dir().join(format!("heimr-overview-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("boss/Developer")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let dir = std::fs::canonicalize(dir).unwrap();
        let scutil = dir.join("bin/scutil");
        std::fs::write(&scutil, "#!/bin/sh\necho Boss\n").unwrap();
        std::fs::set_permissions(&scutil, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(
            dir.join("gitconfig"),
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        )
        .unwrap();
        let world = World { dir };
        for project in projects {
            world.project(project);
        }
        world
    }

    fn clone_of(&self, project: &str) -> PathBuf {
        self.dir.join("boss/Developer").join(project)
    }

    fn origin(&self, project: &str) -> PathBuf {
        self.dir.join(format!("{project}.git"))
    }

    fn command(&self, program: &str, home: &Path) -> Command {
        let mut c = Command::new(program);
        c.current_dir(&self.dir)
            .env(
                "PATH",
                format!(
                    "{}:/usr/bin:/bin:/usr/sbin:/sbin",
                    self.dir.join("bin").display()
                ),
            )
            .env("HOME", home)
            .env("HEIMR_HOME", home)
            .env("GIT_CONFIG_GLOBAL", self.dir.join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env_remove("SSH_AUTH_SOCK")
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .env_remove("HEIMR_STATE");
        c
    }

    fn read(mut command: Command) -> (i32, String) {
        let o = command.output().unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        (o.status.code().unwrap_or(-1), text)
    }

    fn git(&self, args: &[&str]) {
        let mut c = self.command("git", &self.dir.join("boss"));
        c.args(args);
        let (code, out) = World::read(c);
        assert_eq!(code, 0, "git {args:?}: {out}");
    }

    fn boss(&self, args: &[&str]) -> (i32, String) {
        let mut c = self.command(env!("CARGO_BIN_EXE_heimr"), &self.dir.join("boss"));
        c.args(args);
        World::read(c)
    }

    fn project(&self, name: &str) {
        let origin = self.origin(name).to_string_lossy().into_owned();
        let clone = self.clone_of(name).to_string_lossy().into_owned();
        self.git(&["init", "--quiet", "--bare", &origin]);
        self.git(&["clone", "--quiet", &origin, &clone]);
        std::fs::write(self.clone_of(name).join("heimr.toml"), CONFIG).unwrap();
        self.git(&["-C", &clone, "add", "heimr.toml"]);
        self.git(&["-C", &clone, "commit", "--quiet", "-m", "init"]);
        self.git(&["-C", &clone, "push", "--quiet", "-u", "origin", "main"]);
        let (code, out) = self.boss(&["projects", "add", &clone]);
        assert_eq!(code, 0, "{out}");
    }

    fn run_agent(&self, project: &str) -> String {
        let home = self.dir.join(format!("{project}-t"));
        std::fs::write(home.join("scutil"), "#!/bin/sh\necho T\n").unwrap();
        std::fs::set_permissions(home.join("scutil"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        self.as_t(project, &["agent", "run"])
    }

    fn as_t(&self, project: &str, args: &[&str]) -> String {
        self.there(project, &["--machine", "T"], args)
    }

    fn there(&self, project: &str, name: &[&str], args: &[&str]) -> String {
        let home = self.dir.join(format!("{project}-t"));
        let repo = home.join("repo").to_string_lossy().into_owned();
        let state = home.join("state.json").to_string_lossy().into_owned();
        let mut run = self.command(env!("CARGO_BIN_EXE_heimr"), &home);
        run.args(["--repo", &repo, "--state", &state])
            .args(name)
            .args(args);
        run.env(
            "PATH",
            format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", home.display()),
        );
        World::read(run).1
    }

    fn report(&self, project: &str) -> String {
        let home = self.dir.join(format!("{project}-t"));
        let repo = home.join("repo").to_string_lossy().into_owned();
        std::fs::create_dir_all(&home).unwrap();
        let origin = self.origin(project).to_string_lossy().into_owned();
        self.git(&["clone", "--quiet", &origin, &repo]);
        let key = home.join("control");
        let mut keygen = self.command("ssh-keygen", &home);
        keygen
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "control", "-f"])
            .arg(&key);
        let (code, out) = World::read(keygen);
        assert_eq!(code, 0, "{out}");
        let public = std::fs::read_to_string(home.join("control.pub")).unwrap();
        let grant = serde_json::json!({
            "mode": "settings", "keys": [public.trim()], "areas": [],
            "until": null, "poll": 0, "granted": 0
        });
        std::fs::write(home.join("remote.json"), grant.to_string()).unwrap();
        let out = self.run_agent(project);
        let mut print = self.command("ssh-keygen", &home);
        print
            .args(["-l", "-E", "sha256", "-f"])
            .arg(home.join("remote-key.pub"));
        let (code, line) = World::read(print);
        assert_eq!(code, 0, "{line}\n{out}");
        line.split_whitespace().nth(1).unwrap().to_string()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn row<'a>(out: &'a str, project: &str) -> Vec<&'a str> {
    out.lines()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .find(|w| w.len() > 2 && w[0] == project && w[1] == "T")
        .unwrap_or_else(|| panic!("no row for {project}: {out}"))
}

#[test]
fn one_table_shows_the_machines_of_every_project() {
    let world = World::new("table", &["fleet", "kunde-a"]);
    let all = ["fleet", "status", "--all-projects"];
    let (code, out) = world.boss(&all);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("No machine reports yet."), "{out}");
    assert!(!out.contains("Boss"), "{out}");

    let prints = ["fleet", "kunde-a"].map(|p| world.report(p));
    let (code, out) = world.boss(&all);
    assert_eq!(code, 1, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for (project, print) in ["fleet", "kunde-a"].iter().zip(&prints) {
        assert!(
            flat.contains(&format!("heimr --project {project} fleet trust T {print}")),
            "{out}"
        );
    }

    let trust = ["--project", "fleet", "fleet", "trust", "T", &prints[0]];
    let (code, out) = world.boss(&trust);
    assert_eq!(code, 0, "{out}");
    let (code, out) = world.boss(&all);
    assert_eq!(code, 1, "{out}");
    assert_eq!(row(&out, "fleet")[2], "settings", "{out}");
    assert!(
        row(&out, "kunde-a").contains(&"trusted"),
        "a key trusted in one project shows nothing about the other: {out}"
    );

    let trust = ["--project", "kunde-a", "fleet", "trust", "T", &prints[1]];
    assert_eq!(world.boss(&trust).0, 0);
    let (code, out) = world.boss(&all);
    assert_eq!(code, 0, "{out}");
    for project in ["fleet", "kunde-a"] {
        assert_eq!(row(&out, project).last(), Some(&"1"), "{out}");
        assert!(
            out.contains(&format!("heimr --project {project} fleet plan")),
            "{out}"
        );
    }
    assert!(
        out.contains("2 of 2 machines need attention, in fleet and kunde-a."),
        "{out}"
    );

    std::fs::rename(world.origin("kunde-a"), world.dir.join("away.git")).unwrap();
    let (code, out) = world.boss(&all);
    assert_eq!(code, 1, "{out}");
    assert_eq!(row(&out, "fleet").last(), Some(&"1"), "{out}");
    assert!(out.contains("kunde-a: git fetch"), "{out}");
    assert!(out.contains("1 of 2 projects could not be read."), "{out}");
}

#[test]
fn a_broken_or_missing_project_does_not_hide_the_others() {
    let world = World::new("broken", &["a", "b", "c"]);
    std::fs::write(world.clone_of("a").join("heimr.toml"), "[machine.T\n").unwrap();
    std::fs::remove_dir_all(world.clone_of("b")).unwrap();
    let (code, out) = world.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!(code, 1, "{out}");
    assert!(row(&out, "c").contains(&"report"), "{out}");
    assert!(
        out.contains("a: ") && out.contains("b: no heimr.toml"),
        "{out}"
    );
    assert!(out.contains("2 of 3 projects could not be read."), "{out}");
}

#[test]
fn only_status_goes_over_all_projects_and_only_on_its_own() {
    let world = World::new("usage", &["a"]);
    let repo = world.clone_of("a").to_string_lossy().into_owned();
    for args in [
        &["fleet", "apply", "--all-projects", "--yes"][..],
        &["fleet", "upgrade", "--all-projects", "--yes"],
        &["fleet", "restart", "--all-projects", "--yes"],
        &["fleet", "unlock", "--all-projects"],
        &["fleet", "plan", "--all-projects"],
        &["fleet", "status", "--all-projects", "--ssh"],
        &["fleet", "status", "--all-projects", "--machines", "T"],
        &["--project", "a", "fleet", "status", "--all-projects"],
        &["--repo", &repo, "fleet", "status", "--all-projects"],
        &["--state", "/x.json", "fleet", "status", "--all-projects"],
    ] {
        let (code, out) = world.boss(args);
        assert_eq!(code, 2, "{args:?}: {out}");
    }
    let (code, out) = world.boss(&["projects", "remove", "a"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = world.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("No projects are listed"), "{out}");
}

#[test]
fn a_project_that_parses_but_does_not_load_is_not_called_fine() {
    let world = World::new("loads", &["a"]);
    let broken = CONFIG.replace("control = true", "control = true\nprofiles = [\"gone\"]");
    std::fs::write(world.clone_of("a").join("heimr.toml"), broken).unwrap();
    let (single, _) = world.boss(&["--project", "a", "fleet", "status"]);
    let (all, out) = world.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!((single, all), (1, 1), "{out}");
    assert!(out.contains("1 of 1 project could not be read."), "{out}");
}

#[test]
fn a_project_without_advice_gets_no_hints() {
    let world = World::new("advice", &["a"]);
    let print = world.report("a");
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let all = ["fleet", "status", "--all-projects"];
    assert!(world.boss(&all).1.contains("heimr --project a fleet plan"));
    let quiet = format!("{CONFIG}\n[settings]\nadvice = false\n");
    std::fs::write(world.clone_of("a").join("heimr.toml"), quiet).unwrap();
    let (_, out) = world.boss(&all);
    assert!(!out.contains("fleet plan"), "{out}");
}

#[test]
fn a_failed_run_is_named_even_when_quiet() {
    let world = World::new("failed", &["a"]);
    let print = world.report("a");
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let config = world.clone_of("a").join("heimr.toml");
    let clone = world.clone_of("a").to_string_lossy().into_owned();
    std::fs::write(&config, "[machine.T\n").unwrap();
    world.git(&["-C", &clone, "pull", "--quiet", "--rebase", "--autostash"]);
    world.git(&["-C", &clone, "commit", "--quiet", "-am", "broken"]);
    world.git(&["-C", &clone, "push", "--quiet"]);
    std::fs::write(&config, CONFIG).unwrap();
    world.run_agent("a");
    let (code, out) = world.boss(&["--quiet", "fleet", "status", "--all-projects"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("1 of 1 machine needs attention, in a."),
        "{out}"
    );
}

#[test]
fn a_config_broken_by_hand_reaches_the_control_mac() {
    let world = World::new("by-hand", &["a"]);
    let print = world.report("a");
    let status = ["--project", "a", "fleet", "status"];
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let config = world.dir.join("a-t/repo/heimr.toml");
    let unknown = CONFIG.replace("[machine.T]", "[machine.Other]");
    let head = || std::fs::read_to_string(world.dir.join("a-t/repo/.git/refs/heads/main")).unwrap();
    for (broken, why) in [
        (Some("[machine.T\nhunter2"), "cannot parse heimr.toml"),
        (Some(unknown.as_str()), "no [machine.T] section"),
        (None, "no heimr.toml in"),
    ] {
        match broken {
            Some(text) => std::fs::write(&config, text).unwrap(),
            None => std::fs::remove_file(&config).unwrap(),
        }
        let (before, tip) = (head(), world.commit("a", &format!("{}.txt", why.len())));
        world.put_main_at("a", &tip);
        let said = world.run_agent("a");
        assert!(flat(&said).contains(why), "{said}");
        assert_eq!(head(), before, "new commits wait until the file loads");
        let (code, out) = world.boss(&status);
        assert_eq!(code, 1, "{out}");
        let told = format!("failed: heimr.toml does not load ({why}");
        assert!(flat(&out).contains(&told), "{out}");
        assert!(!out.contains("this Mac"), "{out}");
        assert!(!out.contains("hunter2"), "{out}");
        let now = std::fs::read_to_string(&config).ok();
        assert_eq!(
            now.as_deref(),
            broken,
            "the agent leaves the file unchanged"
        );
        let said = world.as_t("a", &["sync"]);
        assert!(flat(&said).contains(why), "{said}");
        let only_the_section = broken == Some(unknown.as_str());
        assert_eq!(head() != before, only_the_section, "{said}");
        std::fs::write(&config, CONFIG).unwrap();
        world.run_agent("a");
        assert_eq!(head().trim(), tip);
        assert_eq!(world.boss(&status).0, 0, "{why}");
    }
}

#[test]
fn damaged_records_of_the_agent_reach_the_control_mac() {
    let world = World::new("records", &["a"]);
    let print = world.report("a");
    let status = ["--project", "a", "fleet", "status"];
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let home = world.dir.join("a-t");
    for (name, broken, why) in [
        ("state.json", "{", "cannot be read"),
        ("state.json", r#"{"entries": "hunter2"}"#, "cannot be read"),
        ("agent.json", "{", "cannot be used"),
        ("agent.json", r#"{"allow": "hunter2"}"#, "cannot be used"),
        ("agent.json", r#"{"allow": ["hunter2"]}"#, "cannot be used"),
    ] {
        let file = home.join(name);
        let before = std::fs::read(&file).ok();
        std::fs::write(&file, broken).unwrap();
        let said = world.run_agent("a");
        let (code, out) = world.boss(&status);
        assert_eq!(code, 1, "{broken}: {said}{out}");
        for part in ["failed: the ", &format!("{name} {why}")] {
            assert!(flat(&out).contains(part), "{part}: {out}");
        }
        assert!(!out.contains("hunter2"), "{out}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), broken, "{said}");
        match before {
            Some(bytes) => std::fs::write(&file, bytes).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        let said = world.run_agent("a");
        assert_eq!(world.boss(&status).0, 0, "{broken}: {said}");
    }
}

impl World {
    fn put_config(&self, project: &str, text: &str) {
        std::fs::write(self.clone_of(project).join("heimr.toml"), text).unwrap();
        self.in_clone(project, &["commit", "--quiet", "-am", "config"]);
        self.in_clone(project, &["push", "--quiet"]);
    }

    fn taken_by_hand(&self, project: &str) {
        let repo = self.dir.join(format!("{project}-t/repo"));
        self.git(&["-C", &repo.to_string_lossy(), "pull", "--quiet"]);
    }

    fn agent_by_computer_name(&self, project: &str, name: &str) -> String {
        let home = self.dir.join(format!("{project}-t"));
        std::fs::write(home.join("scutil"), format!("#!/bin/sh\necho {name}\n")).unwrap();
        self.there(project, &[], &["agent", "run"])
    }
}

const NO_SECTION: &str = "no [machine.T] section in heimr.toml";

#[test]
fn a_section_missing_in_the_last_commit_comes_with_a_newer_one() {
    let world = World::new("no-section", &["a"]);
    let print = world.report("a");
    let status = ["--project", "a", "fleet", "status"];
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let gone = CONFIG.replace("[machine.T]", "[machine.Other]");
    let head = || std::fs::read_to_string(world.dir.join("a-t/repo/.git/refs/heads/main")).unwrap();
    let named = || world.run_agent("a");
    let by_computer_name = || world.agent_by_computer_name("a", "T");
    for run in [&named as &dyn Fn() -> String, &by_computer_name] {
        world.put_config("a", &gone);
        world.taken_by_hand("a");
        let said = run();
        assert!(flat(&said).contains(NO_SECTION), "{said}");
        world.put_config("a", &format!("{gone}\n"));
        run();
        let report = world.dir.join("a-t/Library/Logs/heimr/report.json");
        let report = std::fs::read_to_string(report).unwrap();
        assert!(report.contains("\"ok\": false"), "{report}");
        assert!(report.contains("\"in_sync\": 0"), "{report}");
        world.put_config("a", CONFIG);
        let said = run();
        assert_eq!(head().trim(), world.tip("a"), "{said}");
        let (code, out) = world.boss(&status);
        assert_eq!(code, 0, "{said}{out}");
    }
}

#[test]
fn a_broken_file_and_a_missing_section_are_named_together() {
    let world = World::new("no-section-by-hand", &["a"]);
    let print = world.report("a");
    let status = ["--project", "a", "fleet", "status"];
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    world.put_config("a", &CONFIG.replace("[machine.T]", "[machine.Other]"));
    world.taken_by_hand("a");
    let config = world.dir.join("a-t/repo/heimr.toml");
    let broken = "[machine.T\nhunter2";
    std::fs::write(&config, broken).unwrap();
    world.put_config("a", CONFIG);
    for run in [world.run_agent("a"), world.agent_by_computer_name("a", "T")] {
        let (code, out) = world.boss(&status);
        assert_eq!(code, 1, "{run}{out}");
        for part in [
            "failed: heimr.toml does not load (cannot parse heimr.toml",
            "the last commit has no [machine.T] section",
        ] {
            assert!(flat(&out).contains(part), "{part}: {run}{out}");
        }
        assert!(!out.contains("hunter2"), "{out}");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), broken);
    }
    let repo = world.dir.join("a-t/repo").to_string_lossy().into_owned();
    world.git(&["-C", &repo, "checkout", "--quiet", "--", "heimr.toml"]);
    let said = world.run_agent("a");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), CONFIG, "{said}");
    assert_eq!(world.boss(&status).0, 0, "{said}");
}

#[test]
fn a_name_the_agent_never_ran_under_publishes_nothing() {
    let world = World::new("other-name", &["a"]);
    world.report("a");
    for said in [
        world.agent_by_computer_name("a", "Typo"),
        world.there("a", &["--machine", "Typo"], &["agent", "run"]),
    ] {
        assert!(flat(&said).contains("Typo"), "{said}");
        let reports = world.origin("a").join("refs/heads/heimr/reports");
        let names: Vec<_> = std::fs::read_dir(reports).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "{said}");
    }
}

#[test]
fn settings_that_wait_for_a_login_are_named_for_every_project() {
    let w = World::new("login", &["film"]);
    let print = w.report("film");
    let trust = ["--project", "film", "fleet", "trust", "T", &print];
    let (code, out) = w.boss(&trust);
    assert_eq!(code, 0, "{out}");
    let stat = w.dir.join("film-t/stat");
    std::fs::write(&stat, "#!/bin/sh\necho root\n").unwrap();
    std::fs::set_permissions(&stat, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::remove_file(w.dir.join("film-t/Library/Logs/heimr/report.json")).unwrap();
    w.as_t("film", &["agent", "tick"]);
    let (code, out) = w.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("film: T: nobody is logged in at the screen"),
        "{out}"
    );
    std::fs::write(w.dir.join("film-t/state.secrets"), "no json").unwrap();
    std::fs::remove_file(w.dir.join("film-t/Library/Logs/heimr/report.json")).unwrap();
    w.as_t("film", &["agent", "tick"]);
    let (_, out) = w.boss(&["fleet", "status", "--all-projects"]);
    assert!(
        out.contains("film: T: heimr cannot tell there where a value it filled in is"),
        "{out}"
    );
}

#[test]
fn a_mac_that_stopped_is_off_and_a_deleted_report_needs_a_look() {
    let world = World::new("stopped", &["a"]);
    let print = world.report("a");
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let all = ["fleet", "status", "--all-projects"];
    let (code, out) = world.boss(&all);
    assert_eq!(code, 0, "{out}");
    let off = world.as_t("a", &["remote", "off"]);
    let (code, out) = world.boss(&all);
    assert_eq!(code, 0, "{off}\n{out}");
    assert_eq!(row(&out, "a")[2], "off", "{out}");
    assert!(out.contains("No machine reports yet."), "{out}");
    let origin = world.origin("a").to_string_lossy().into_owned();
    world.git(&[
        "--git-dir",
        &origin,
        "update-ref",
        "-d",
        "refs/heads/heimr/reports/T",
    ]);
    let (code, out) = world.boss(&all);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("without the signed last report"), "{out}");
}

#[test]
fn a_report_not_renewed_for_long_needs_a_look() {
    let world = World::new("stale", &["a"]);
    let print = world.report("a");
    let home = world.dir.join("a-t");
    let work = world.dir.join("a-old");
    let origin = world.origin("a").to_string_lossy().into_owned();
    let work_text = work.to_string_lossy().into_owned();
    world.git(&[
        "clone",
        "--quiet",
        "--branch",
        "heimr/reports/T",
        &origin,
        &work_text,
    ]);
    let file = work.join("reports/T.json");
    let mut report: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let old = report["at"].as_u64().unwrap() - heimr::remote::STALE_SECS - 3600;
    report["at"] = old.into();
    let body = format!("{}\n", serde_json::to_string_pretty(&report).unwrap());
    std::fs::write(&file, body).unwrap();
    std::fs::remove_file(work.join("reports/T.json.sig")).unwrap();
    let mut sign = world.command("ssh-keygen", &home);
    sign.args(["-q", "-Y", "sign", "-n", "heimr-report", "-f"])
        .arg(home.join("remote-key"))
        .arg(&file);
    let (code, out) = World::read(sign);
    assert_eq!(code, 0, "{out}");
    world.git(&["-C", &work_text, "commit", "--quiet", "-am", "older"]);
    world.git(&[
        "-C",
        &work_text,
        "push",
        "--quiet",
        "--force",
        "origin",
        "heimr/reports/T",
    ]);
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let (code, out) = world.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("(stale)"), "{out}");
    assert!(out.contains("has not reported for over 12 h"), "{out}");
}

impl World {
    fn in_clone(&self, project: &str, args: &[&str]) {
        let clone = self.clone_of(project).to_string_lossy().into_owned();
        self.git(&[&["-C", clone.as_str()], args].concat());
    }

    fn tip(&self, project: &str) -> String {
        let mut c = self.command("git", &self.dir.join("boss"));
        c.arg("-C").arg(self.clone_of(project));
        c.args(["rev-parse", "HEAD"]);
        World::read(c).1.trim().to_string()
    }

    fn commit(&self, project: &str, name: &str) -> String {
        std::fs::write(self.clone_of(project).join(name), name).unwrap();
        self.in_clone(project, &["add", name]);
        self.in_clone(project, &["commit", "--quiet", "-m", name]);
        self.tip(project)
    }

    fn put_main_at(&self, project: &str, commit: &str) {
        let target = format!("{commit}:refs/heads/main");
        self.in_clone(project, &["push", "--quiet", "--force", "origin", &target]);
    }

    fn notes_after_a_run(&self, project: &str) -> String {
        self.run_agent(project);
        let home = self.dir.join(format!("{project}-t"));
        let file = home.join("Library/Logs/heimr/report.json");
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let notes = report["notes"].to_string();
        assert!(!notes.contains("this Mac"), "{notes}");
        notes
    }
}

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn back(from: &str, to: &str) -> String {
    format!("moved back from {} to {}", &from[..8], &to[..8])
}

#[test]
fn a_rewritten_branch_is_followed_by_name_until_the_mac_takes_it() {
    let world = World::new("rewritten", &["a"]);
    let print = world.report("a");
    let status = ["--project", "a", "fleet", "status"];
    let all = ["fleet", "status", "--all-projects"];
    let (_, out) = world.boss(&status);
    let command = format!("heimr --project a fleet trust T {print}");
    assert!(flat(&out).contains(&command), "{out}");
    assert_eq!(
        world
            .boss(&["--project", "a", "fleet", "trust", "T", &print])
            .0,
        0
    );
    let old = world.commit("a", "old.txt");
    world.put_main_at("a", &old);
    assert!(!world.notes_after_a_run("a").contains("went back"));
    assert_eq!(world.boss(&status).0, 0);
    world.in_clone("a", &["reset", "--quiet", "--hard", "HEAD~1"]);
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let new = world.commit("a", "new.txt");
    world.put_main_at("a", &new);
    for _ in 0..2 {
        let notes = world.notes_after_a_run("a");
        assert!(notes.contains(&back(&old, &new)), "{notes}");
        assert!(
            notes.contains("because the branch was rewritten"),
            "{notes}"
        );
    }
    for asked in [&status[..], &all[..]] {
        let (code, out) = world.boss(asked);
        assert_eq!(code, 1, "{out}");
        let said =
            "T works with other commits than the repository, because the branch was rewritten";
        assert!(flat(&out).contains(said), "{out}");
    }
    world.put_main_at("a", &old);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains(&back(&new, &old)), "{notes}");
    world.put_main_at("a", &new);
    world.as_t("a", &["sync"]);
    let notes = world.notes_after_a_run("a");
    assert!(!notes.contains("went back"), "{notes}");
    assert_eq!(world.boss(&status).0, 0);
    world.put_main_at("a", &old);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains(&back(&new, &old)), "{notes}");
    world.put_main_at("a", &new);
    let notes = world.notes_after_a_run("a");
    assert!(!notes.contains("went back"), "{notes}");
}

#[test]
fn own_commits_and_open_changes_are_named_as_the_reason() {
    let world = World::new("reasons", &["a", "b"]);
    for (project, reason) in [
        ("a", "commits were made that the branch does not have"),
        ("b", "files were changed and not committed: one.txt"),
    ] {
        let print = world.report(project);
        let trust = ["--project", project, "fleet", "trust", "T", &print];
        assert_eq!(world.boss(&trust).0, 0);
        let repo = world.dir.join(format!("{project}-t/repo"));
        let place = repo.to_string_lossy().into_owned();
        std::fs::write(repo.join("one.txt"), "mine").unwrap();
        if project == "a" {
            world.git(&["-C", &place, "add", "one.txt"]);
            world.git(&["-C", &place, "commit", "--quiet", "-m", "mine"]);
        }
        let tip = world.commit(project, "one.txt");
        world.put_main_at(project, &tip);
        let notes = world.notes_after_a_run(project);
        assert!(notes.contains(reason), "{notes}");
        assert!(!notes.contains("rewritten"), "{notes}");
        let (_, out) = world.boss(&["--project", project, "fleet", "status"]);
        let there = format!(
            "T works with other commits than the repository, because {reason}; run heimr sync on that Mac"
        );
        assert!(flat(&out).contains(&there), "{out}");
    }
}

#[test]
fn an_open_step_of_git_is_named_as_the_reason() {
    let world = World::new("merging", &["a"]);
    let print = world.report("a");
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    let repo = world.dir.join("a-t/repo");
    let place = repo.to_string_lossy().into_owned();
    let there = |args: &[&str]| world.git(&[&["-C", &place], args].concat());
    std::fs::write(repo.join("one.txt"), "mine").unwrap();
    there(&["add", "one.txt"]);
    there(&["commit", "--quiet", "-m", "mine"]);
    let tip = world.commit("a", "two.txt");
    world.put_main_at("a", &tip);
    there(&["fetch", "--quiet"]);
    there(&["merge", "--quiet", "--no-commit", "origin/main"]);
    let notes = world.notes_after_a_run("a");
    let reason = |step: &str| {
        format!("a {step} is not finished in the repository, so new commits do not arrive until it is finished or aborted")
    };
    assert!(notes.contains(&reason("merge")), "{notes}");
    let (code, out) = world.boss(&["--project", "a", "fleet", "status"]);
    assert_eq!(code, 1, "{out}");
    let said = |step: &str| {
        format!("T works with other commits than the repository, because a {step} is not finished there; finish or abort it on that Mac")
    };
    assert!(flat(&out).contains(&said("merge")), "{out}");

    there(&["merge", "--abort"]);
    there(&[
        "-c",
        "sequence.editor=echo break >>",
        "rebase",
        "--quiet",
        "-i",
        "origin/main",
    ]);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains(&reason("rebase")), "{notes}");
    assert!(!notes.contains("no branch is checked out"), "{notes}");
    let (code, out) = world.boss(&["--project", "a", "fleet", "status"]);
    assert_eq!(code, 1, "{out}");
    assert!(flat(&out).contains(&said("rebase")), "{out}");

    there(&["rebase", "--abort"]);
    for (name, step) in [
        ("CHERRY_PICK_HEAD", "cherry-pick"),
        ("REVERT_HEAD", "revert"),
    ] {
        let open = repo.join(".git").join(name);
        std::fs::write(&open, format!("{tip}\n")).unwrap();
        let notes = world.notes_after_a_run("a");
        assert!(notes.contains(&reason(step)), "{notes}");
        let (code, out) = world.boss(&["--project", "a", "fleet", "status"]);
        assert_eq!(code, 1, "{out}");
        assert!(flat(&out).contains(&said(step)), "{out}");
        std::fs::remove_file(open).unwrap();
    }
}

impl World {
    fn setting_there(&self, project: &str, k: usize) {
        let tool = self.dir.join(format!("{project}-t/defaults"));
        let script = format!("#!/bin/sh\n[ \"$1 $2\" = 'export dev.heimr.overviewtest' ] || exit 1\necho '<plist version=\"1.0\"><dict><key>k</key><integer>{k}</integer></dict></plist>'\n");
        std::fs::write(&tool, script).unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn with_a_setting_to_apply(name: &str) -> World {
        let world = World::new(name, &["a"]);
        let print = world.report("a");
        let trust = ["--project", "a", "fleet", "trust", "T", &print];
        assert_eq!(world.boss(&trust).0, 0);
        world.setting_there("a", 1);
        let policy = "{\"allow\": [\"defaults\"], \"domains\": [\"dev.heimr.overviewtest\"]}";
        std::fs::write(world.dir.join("a-t/agent.json"), policy).unwrap();
        world.run_agent("a");
        let config = CONFIG.replace("k = 1", "k = 2");
        let config = format!("{config}\n[automation]\nauto_apply = [\"defaults\"]\n");
        std::fs::write(world.clone_of("a").join("heimr.toml"), config).unwrap();
        world.in_clone("a", &["commit", "--quiet", "-am", "next"]);
        world.in_clone("a", &["push", "--quiet"]);
        world
    }

    fn says_why_nothing_is_applied(&self, why: &str) {
        self.run_agent("a");
        let why = format!("T: the agent applies nothing, because {why}");
        let one = ["--project", "a", "fleet"];
        for asked in [&["status"][..], &["report"], &["status", "--json"]] {
            let (code, out) = self.boss(&[&one[..], asked].concat());
            assert_eq!(code, 0, "{out}");
            assert!(flat(&out).contains(&why), "{asked:?}: {why}: {out}");
        }
        let (code, out) = self.boss(&["fleet", "status", "--all-projects"]);
        assert_eq!(code, 0, "{out}");
        assert!(flat(&out).contains(&format!("a: {why}")), "{out}");
    }
}

#[test]
fn work_left_open_in_the_repository_there_is_named_on_the_control_mac() {
    let world = World::with_a_setting_to_apply("blocked");
    let repo = world.dir.join("a-t/repo");
    let place = repo.to_string_lossy().into_owned();
    let there = |args: &[&str]| world.git(&[&["-C", &place], args].concat());
    std::fs::write(repo.join("todo.txt"), "later").unwrap();
    world.says_why_nothing_is_applied("its repository has uncommitted changes: todo.txt");
    there(&["add", "todo.txt"]);
    there(&["commit", "--quiet", "-m", "todo"]);
    there(&["push", "--quiet"]);
    there(&["checkout", "--quiet", "-b", "side"]);
    there(&["commit", "--quiet", "--allow-empty", "-m", "side"]);
    there(&["checkout", "--quiet", "main"]);
    there(&["commit", "--quiet", "--allow-empty", "-m", "main"]);
    there(&["push", "--quiet"]);
    there(&["merge", "--quiet", "--no-commit", "side"]);
    world.in_clone("a", &["pull", "--quiet"]);
    world.says_why_nothing_is_applied("a merge is not finished in its repository");
    there(&["merge", "--abort"]);
    world.run_agent("a");
    let (_, out) = world.boss(&["--project", "a", "fleet", "status"]);
    assert!(!flat(&out).contains("applies nothing"), "{out}");
}

#[test]
fn a_mac_that_switched_off_gets_no_request() {
    let world = World::new("asked-off", &["a"]);
    let print = world.report("a");
    let trust = ["--project", "a", "fleet", "trust", "T", &print];
    assert_eq!(world.boss(&trust).0, 0);
    world.as_t("a", &["remote", "off"]);
    let ask = ["--project", "a", "fleet", "apply", "--yes", "--wait", "1"];
    let (code, out) = world.boss(&ask);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("remote control is off on T"), "{out}");
    assert!(!out.contains("Asked T"), "{out}");
}

#[test]
fn a_withdrawn_commit_and_a_detached_head_show_on_the_control_mac() {
    let world = World::new("withdrawn", &["a", "b"]);
    for project in ["a", "b"] {
        let print = world.report(project);
        let trust = ["--project", project, "fleet", "trust", "T", &print];
        assert_eq!(world.boss(&trust).0, 0);
    }
    let old = world.tip("a");
    let bad = world.commit("a", "bad.txt");
    world.put_main_at("a", &bad);
    world.run_agent("a");
    world.put_main_at("a", &old);
    world.run_agent("a");
    let repo = world.dir.join("b-t/repo").to_string_lossy().into_owned();
    world.git(&["-C", &repo, "checkout", "--quiet", "--detach"]);
    world.run_agent("b");
    for (project, why) in [
        ("a", "commits it has were taken off the branch"),
        ("b", "no branch is checked out there"),
    ] {
        let (code, out) = world.boss(&["--project", project, "fleet", "status"]);
        assert_eq!(code, 1, "{out}");
        assert!(flat(&out).contains(why), "{out}");
    }
}

#[test]
fn a_mac_on_another_branch_shows_in_the_overview() {
    let w = World::new("branches", &["infra"]);
    let print = w.report("infra");
    let trust = ["--project", "infra", "fleet", "trust", "T", &print];
    let (code, out) = w.boss(&trust);
    assert_eq!(code, 0, "{out}");
    w.in_clone("infra", &["branch", "--quiet", "-m", "trunk"]);
    w.in_clone("infra", &["push", "--quiet", "-u", "origin", "trunk"]);
    w.in_clone(
        "infra",
        &["commit", "--quiet", "--allow-empty", "-m", "new"],
    );
    w.in_clone("infra", &["push", "--quiet"]);
    w.run_agent("infra");
    let (code, out) = w.boss(&["fleet", "status", "--all-projects"]);
    assert_eq!(code, 1, "{out}");
    let why = "its repository follows the branch main, while this Mac follows trunk";
    assert!(flat(&out).contains(why), "{out}");
    assert!(!out.contains("--except"), "{out}");
}

#[test]
fn a_fleet_command_over_ssh_that_can_ask_nobody_fails() {
    let world = World::new("nobody", &["a"]);
    for command in ["apply", "upgrade"] {
        let ask = ["--project", "a", "fleet", command, "--ssh", "--yes"];
        let (code, out) = world.boss(&ask);
        assert_eq!(code, 1, "{out}");
        assert!(out.contains("no SSH address"), "{out}");
    }
}

#[test]
fn a_project_whose_heimr_toml_leads_elsewhere_is_not_read() {
    let world = World::new("linked", &["a", "b"]);
    std::fs::write(world.dir.join("private"), "password hunter2secret\n").unwrap();
    let config = world.clone_of("a").join("heimr.toml");
    std::fs::remove_file(&config).unwrap();
    std::os::unix::fs::symlink(world.dir.join("private"), &config).unwrap();
    let (_, out) = world.boss(&["fleet", "status", "--all-projects"]);
    assert!(!out.contains("hunter2"), "{out}");
    assert!(out.contains("leads out of the repository"), "{out}");
    std::fs::write(world.dir.join("private"), CONFIG).unwrap();
    let (_, out) = world.boss(&["projects", "list"]);
    assert!(out.contains("heimr.toml does not load"), "{out}");
}

#[test]
fn a_failed_fetch_during_a_merge_claims_no_waiting_commits() {
    let world = World::new("merge-offline", &["a"]);
    world.report("a");
    let repo = world.dir.join("a-t/repo");
    let place = repo.to_string_lossy().into_owned();
    let there = |args: &[&str]| world.git(&[&["-C", &place], args].concat());
    there(&["checkout", "--quiet", "-b", "side"]);
    there(&["commit", "--quiet", "--allow-empty", "-m", "side"]);
    there(&["checkout", "--quiet", "main"]);
    there(&["commit", "--quiet", "--allow-empty", "-m", "main"]);
    there(&["push", "--quiet"]);
    there(&["merge", "--quiet", "--no-commit", "side"]);
    let origin = world.origin("a").to_string_lossy().into_owned();
    let gone = world.dir.join("gone.git").to_string_lossy().into_owned();
    there(&["remote", "set-url", "origin", &gone]);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains("git fetch failed"), "{notes}");
    assert!(!notes.contains("new commits do not arrive"), "{notes}");

    there(&["remote", "set-url", "origin", &origin]);
    world.in_clone("a", &["pull", "--quiet"]);
    world.commit("a", "waits.txt");
    world.in_clone("a", &["push", "--quiet"]);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains("a merge is not finished"), "{notes}");
    there(&["remote", "set-url", "origin", &gone]);
    let notes = world.notes_after_a_run("a");
    assert!(notes.contains("new commits do not arrive"), "{notes}");
}

#[test]
fn what_keeps_the_agent_from_applying_shows_beside_another_reason() {
    let world = World::with_a_setting_to_apply("blocked-too");
    let repo = world.dir.join("a-t/repo");
    let place = repo.to_string_lossy().into_owned();
    let there = |args: &[&str]| world.git(&[&["-C", &place], args].concat());
    world.run_agent("a");
    there(&["commit", "--quiet", "--allow-empty", "-m", "mine"]);
    std::fs::write(repo.join("todo.txt"), "later").unwrap();
    world.run_agent("a");
    let one = ["--project", "a", "fleet"];
    for asked in [
        &[&one[..], &["status"]].concat()[..],
        &[&one[..], &["report"]].concat(),
        &[&one[..], &["status", "--json"]].concat(),
        &["fleet", "status", "--all-projects"],
    ] {
        let (_, out) = world.boss(asked);
        let out = flat(&out);
        for why in [
            "because it has commits that are not pushed",
            "T: the agent applies nothing, because its repository has uncommitted changes: todo.txt",
        ] {
            assert!(out.contains(why), "{asked:?}: {why}: {out}");
        }
    }
    std::fs::remove_file(repo.join("todo.txt")).unwrap();
    there(&["checkout", "--quiet", "--detach"]);
    there(&["bisect", "start", "--no-checkout"]);
    world.run_agent("a");
    let (_, out) = world.boss(&["--project", "a", "fleet", "status"]);
    let out = flat(&out);
    assert!(out.contains("a bisect is not finished there"), "{out}");
    assert!(!out.contains("applies nothing"), "{out}");
}
