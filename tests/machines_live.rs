use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::Duration;

const MANAGE: &str = "[manage]\npackages = false\ndefaults = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\napps = false\nheadless = false\n";

const TOOLS: [(&str, &str); 5] = [
    (
        "ioreg",
        "#!/bin/bash\nid=$(cat \"$HEIMR_HOME/hardware\" 2>/dev/null || echo FIRST)\necho \"    \\\"IOPlatformUUID\\\" = \\\"$id\\\"\"\n",
    ),
    (
        "scutil",
        "#!/bin/bash\n[ \"$1 $2\" = \"--get ComputerName\" ] || exit 1\ncat \"$HEIMR_HOME/name\"\n",
    ),
    (
        "launchctl",
        "#!/bin/bash\necho \"$*\" >> \"$HEIMR_HOME/launchctl\"\nexit 0\n",
    ),
    ("ssh", "#!/bin/bash\nexit 255\n"),
    ("brew", "#!/bin/bash\nexit 1\n"),
];

const NO_TRASH: [&str; 3] = [
    "/usr/bin/sandbox-exec",
    "-p",
    "(version 1)(allow default)(deny process-exec (literal \"/usr/bin/trash\"))(allow process-exec (literal \"/bin/ps\") (with no-sandbox))",
];

fn away_from_the_trash(program: &str) -> Command {
    static WORKS: OnceLock<bool> = OnceLock::new();
    let guarded = |program: &str| {
        let mut command = Command::new(NO_TRASH[0]);
        command.args(&NO_TRASH[1..]).arg(program);
        command
    };
    let works = || {
        let tried = guarded("/usr/bin/true").output();
        tried.is_ok_and(|o| o.status.success())
    };
    match *WORKS.get_or_init(works) {
        true => guarded(program),
        false => Command::new(program),
    }
}

struct World {
    dir: PathBuf,
}

impl Drop for World {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl World {
    fn new(name: &str, config: &str, macs: &[&str]) -> World {
        let dir = std::env::temp_dir().join(format!("heimr-macs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        let world = World {
            dir: dir.canonicalize().unwrap(),
        };
        for (tool, script) in TOOLS {
            let path = world.dir.join("bin").join(tool);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        world.put(
            "gitconfig",
            "[user]\n\tname = Test\n\temail = test@example.invalid\n[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n",
        );
        world.git("", &["init", "--quiet", "--bare", "origin.git"]);
        world.git("", &["init", "--quiet", "seed"]);
        world.put("seed/heimr.toml", config);
        for mac in macs {
            world.put(&format!("seed/files/machines/{mac}/.own"), "own\n");
            world.put(&format!("{mac}/name"), mac);
        }
        world.git("seed", &["add", "heimr.toml", "files"]);
        world.git("seed", &["commit", "--quiet", "-m", "init"]);
        let origin = world.at("origin.git");
        world.git("seed", &["remote", "add", "origin", &origin]);
        world.git("seed", &["push", "--quiet", "-u", "origin", "main"]);
        for mac in macs {
            let repo = format!("{mac}/.config/heimr/repo");
            world.git("", &["clone", "--quiet", &origin, &repo]);
        }
        world
    }

    fn at(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    fn put(&self, name: &str, content: &str) {
        let path = self.dir.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_default()
    }

    fn command(&self, mac: &str, program: &str) -> Command {
        let mut command = away_from_the_trash(program);
        command
            .env_clear()
            .env("PATH", self.at("bin") + ":/usr/bin:/bin:/usr/sbin:/sbin")
            .env("HOME", self.dir.join(mac))
            .env("HEIMR_HOME", self.dir.join(mac))
            .env("GIT_CONFIG_GLOBAL", self.at("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("NO_COLOR", "1")
            .env("TERM", "xterm")
            .env("LANG", "en_US.UTF-8")
            .env("TMPDIR", std::env::temp_dir())
            .current_dir(self.dir.join(mac));
        command
    }

    fn git(&self, cwd: &str, args: &[&str]) -> String {
        let out = self
            .command("", "git")
            .args(["-C", &self.at(cwd)])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {}", text(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn without_files_of(&self, at: &str, mac: &str) {
        let repo = format!("{at}/.config/heimr/repo");
        let folder = format!("files/machines/{mac}");
        self.git(&repo, &["rm", "-r", "--quiet", &folder]);
        self.git(&repo, &["commit", "--quiet", "-m", "no files"]);
    }

    fn heimr(&self, mac: &str, args: &[&str]) -> (i32, String) {
        let out = self
            .command(mac, env!("CARGO_BIN_EXE_heimr"))
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        (out.status.code().unwrap_or(-1), text(&out))
    }

    fn works(&self, mac: &str, args: &[&str]) -> String {
        let (code, out) = self.heimr(mac, args);
        assert_eq!(code, 0, "{mac} {args:?}: {out}");
        if std::env::var_os("HEIMR_SHOW").is_some() {
            println!("=== {mac} {args:?}\n{out}");
        }
        words(&out)
    }

    fn in_a_terminal(&self, mac: &str, args: &[&str], answer: &str) -> (i32, String) {
        let mut child = self
            .command(mac, "/usr/bin/script")
            .args(["-q", "/dev/null", env!("CARGO_BIN_EXE_heimr")])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = child.stdin.take().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        input.write_all(answer.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        (out.status.code().unwrap_or(-1), text(&out))
    }

    fn config(&self, mac: &str) -> String {
        self.read(&format!("{mac}/.config/heimr/repo/heimr.toml"))
    }

    fn agent(&self, mac: &str) -> Vec<String> {
        let plist = self.read(&format!("{mac}/Library/LaunchAgents/dev.heimr.agent.plist"));
        let inside = plist.split("<key>ProgramArguments</key>").nth(1).unwrap();
        let inside = inside.split("</array>").next().unwrap();
        inside
            .split("<string>")
            .skip(1)
            .map(|w| w.split("</string>").next().unwrap().to_string())
            .collect()
    }

    fn agent_runs(&self, mac: &str) -> (i32, String) {
        let words = self.agent(mac);
        let out = self
            .command(mac, &words[0])
            .args(&words[1..])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        if std::env::var_os("HEIMR_SHOW").is_some() {
            println!("=== {mac} agent {words:?}\n{}", text(&out));
        }
        (out.status.code().unwrap_or(-1), text(&out))
    }

    fn kept(&self, mac: &str, stem: &str) -> String {
        self.kept_in(&format!("{mac}/Library/Application Support/heimr"), stem)
    }

    fn remote_log(&self, mac: &str) -> String {
        self.kept_in(&format!("{mac}/Library/Logs/heimr"), "remote")
    }

    fn kept_in(&self, folder: &str, stem: &str) -> String {
        let mut found = std::fs::read_dir(self.dir.join(folder)).unwrap().flatten();
        let file = found.find(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            let hash = name.strip_prefix(stem).and_then(|n| n.strip_prefix('-'));
            hash.is_some_and(|h| h.split('.').next().is_some_and(|h| h.len() == 8))
        });
        std::fs::read_to_string(file.unwrap().path()).unwrap()
    }

    fn direct_key(&self) -> String {
        let folder = self.dir.join("Boss/Library/Application Support/heimr");
        let mut found = std::fs::read_dir(folder).unwrap().flatten();
        let file = found.find(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            name.starts_with("direct-key") && name.ends_with(".pub")
        });
        let line = std::fs::read_to_string(file.unwrap().path()).unwrap();
        line.trim().to_string()
    }

    fn branches(&self) -> String {
        self.git(
            "origin.git",
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )
    }

    fn fleet_file(&self) -> String {
        let folder = self.dir.join("Boss/Library/Application Support/heimr");
        let found = std::fs::read_dir(folder).unwrap().flatten();
        let mut names = found.map(|f| f.file_name().to_string_lossy().into_owned());
        let name = names.find(|n| n.starts_with("fleet-") && n.ends_with(".json"));
        let name = name.unwrap();
        format!("Boss/Library/Application Support/heimr/{name}")
    }

    fn fleet_notes(&self) -> String {
        self.read(&self.fleet_file())
    }

    fn controlled(&self) {
        let key = self.at("control");
        let made = self
            .command("", "ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", "control", "-f", &key])
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", text(&made));
        self.works("Desk", &["agent", "install"]);
        let public = self.at("control.pub");
        let allow = ["remote", "allow", "--mode", "settings", "--key", &public];
        let (code, out) = self.in_a_terminal("Desk", &allow, "y\n");
        assert_eq!(code, 0, "{out}");
        self.works("Boss", &["fleet", "key", "--direct"]);
        let direct = self.direct_key();
        let on = ["remote", "direct", "on", "--key", &direct];
        let (code, out) = self.in_a_terminal("Desk", &on, "y\n");
        assert_eq!(code, 0, "{out}");
        self.agent_runs("Desk");
        let shown = self.works("Desk", &["remote", "status"]);
        let print = shown.split("signed with SHA256:").nth(1).unwrap();
        let print = format!("SHA256:{}", print.split(' ').next().unwrap());
        self.works("Boss", &["fleet", "trust", "Desk", &print]);
    }
}

impl World {
    fn desk_reports_like_an_older_heimr(&self) {
        let branch = ["clone", "--quiet", "--branch", "heimr/reports/Desk"];
        let work = self.at("older");
        self.git(
            "",
            &[&branch[..], &[&self.at("origin.git"), &work]].concat(),
        );
        let file = "older/reports/Desk.json";
        let mut report: serde_json::Value = serde_json::from_str(&self.read(file)).unwrap();
        report.as_object_mut().unwrap().remove("undo").unwrap();
        report["version"] = "0.3.2".into();
        self.put(file, &serde_json::to_string_pretty(&report).unwrap());
        std::fs::remove_file(self.at("older/reports/Desk.json.sig")).unwrap();
        let folder = self.dir.join("Desk/Library/Application Support/heimr");
        let mut kept = std::fs::read_dir(folder).unwrap().flatten();
        let key = kept.find(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            name.starts_with("remote-key") && !name.ends_with(".pub")
        });
        let mut sign = self.command("", "ssh-keygen");
        sign.args(["-q", "-Y", "sign", "-n", "heimr-report", "-f"]);
        let signed = sign.arg(key.unwrap().path()).arg(self.at(file)).output();
        let signed = signed.unwrap();
        assert!(signed.status.success(), "{}", text(&signed));
        self.git("older", &["add", "."]);
        self.git("older", &["commit", "--quiet", "-m", "older"]);
        self.git("older", &["push", "--quiet"]);
    }
}

fn trio() -> String {
    format!("[machine.Boss]\n\n# the one by the window\n[machine.Desk] # mine\nssh = \"me@desk\"\n\n[machine.Mini]\n\n{MANAGE}")
}

const REPO: &str = "Desk/.config/heimr/repo";

fn studio_reports(world: &World) {
    let said = world.works("Boss", &["fleet", "status"]);
    let row = said.split("Studio settings").nth(1);
    let row = row.unwrap_or_else(|| panic!("Studio is not accepted: {said}"));
    assert!(row.contains(" ago 1 0 0 0 0"), "{said}");
    assert!(!said.contains("Desk"), "{said}");
}

fn desk_is_studio(world: &World) {
    let words = world.agent("Desk");
    let at = words.iter().position(|w| w == "--machine").unwrap();
    assert_eq!(words[at + 1], "Studio", "{words:?}");
    let allowed = world.read("Desk/.ssh/authorized_keys");
    assert_eq!(allowed.matches(" --machine Studio --state ").count(), 1);
    assert_eq!(allowed.lines().count(), 2, "{allowed}");
    assert!(allowed.starts_with("# mine\n"), "{allowed}");
    let line = allowed.lines().nth(1).unwrap();
    assert!(world
        .kept("Desk", "remote-direct")
        .contains("--machine Studio"));
    assert!(line.starts_with("restrict,command="), "{line}");
    let said = world.works("Desk", &["--machine", "Studio", "status"]);
    assert!(
        said.contains("Everything in sync on Studio (1 entry)"),
        "{said}"
    );
    let said = world.works("Desk", &["--machine", "Studio", "remote", "status"]);
    assert!(said.contains("direct requests over SSH"), "{said}");
    let said = world.works("Desk", &["machine", "rename", "Desk", "Studio"]);
    assert!(
        said.contains("Nothing is left under the name Desk"),
        "{said}"
    );
}

fn two_controlled(name: &str) -> World {
    let world = World::new(name, &trio(), &["Boss", "Desk"]);
    world.put("Desk/.ssh/authorized_keys", "# mine\n");
    world.works("Desk", &["apply", "--all", "--yes"]);
    world.controlled();
    world
}

#[test]
fn a_mac_that_renames_itself_stays_in_step_and_trusted() {
    let world = two_controlled("own");
    let before = world.config("Desk");
    let said = world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(said.contains("On the Mac that controls this one"), "{said}");
    assert_eq!(
        world.config("Desk"),
        before.replace("[machine.Desk]", "[machine.Studio]")
    );
    let staged = world.git(REPO, &["status", "--short"]);
    assert!(
        staged.contains("R  files/machines/Desk/.own -> files/machines/Studio/.own"),
        "{staged}"
    );
    desk_is_studio(&world);
    world.works("Desk", &["--machine", "Studio", "commit", "--push"]);
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    world.works("Boss", &["sync"]);
    assert!(world.branches().contains("heimr/reports/Desk"));
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(
        said.contains("the last one under the old name is deleted"),
        "{said}"
    );
    assert_eq!(world.branches(), "heimr/reports/Studio\nmain");
    studio_reports(&world);
}

#[test]
fn a_new_permission_names_the_key_it_drops_before_the_question() {
    let world = two_controlled("drops");
    let direct = world.direct_key();
    let allow = ["remote", "allow", "--mode", "settings", "--key", &direct];
    let (code, said) = world.in_a_terminal("Desk", &allow, "n\n");
    assert_eq!(code, 2, "{said}");
    let said = words(&said);
    let dropped = said.find("without its --key takes no more requests from it");
    assert!(dropped.is_some(), "{said}");
    assert!(dropped < said.find("Let this key send requests"), "{said}");
}

const NEEDS_NEWER: &str = "A heimr there that is older than 0.4.0 has to be updated first";

#[test]
fn a_mac_with_an_older_heimr_is_told_to_update_before_it_follows_a_rename() {
    let world = two_controlled("older");
    world.desk_reports_like_an_older_heimr();
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    let way = "Desk runs heimr 0.3.2, which does not support heimr machine rename. Once the new name is published, update heimr there first, then run these two: heimr sync heimr machine rename Desk Studio --follow";
    assert!(said.contains(way), "{said}");
    assert!(!said.contains(NEEDS_NEWER), "{said}");
    world.works("Boss", &["commit", "--push"]);
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    let way = "still reports as Desk, its name before the rename, and runs heimr 0.3.2, which does not support heimr machine rename; once the new name is published, update heimr there, then heimr sync and heimr machine rename Desk Studio --follow on that Mac change it there";
    assert!(words(&said).contains(way), "{said}");
}

#[test]
fn a_mac_that_stopped_reporting_is_not_said_to_have_an_older_heimr() {
    let world = two_controlled("stopped");
    world.works("Desk", &["remote", "off"]);
    let report = world.git(
        "origin.git",
        &["show", "heimr/reports/Desk:reports/Desk.json"],
    );
    assert!(report.contains("\"mode\": \"off\""), "{report}");
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(
        said.contains("run these two: heimr sync heimr machine rename Desk Studio --follow"),
        "{said}"
    );
    assert!(!said.contains("does not support"), "{said}");
}

#[test]
fn a_mac_with_an_older_heimr_is_not_sent_to_uninstall() {
    let world = two_controlled("older-gone");
    world.desk_reports_like_an_older_heimr();
    world.without_files_of("Boss", "Desk");
    let said = world.works("Boss", &["fleet", "remove", "Desk", "--yes"]);
    let way = "run these two there: heimr remote off heimr agent uninstall";
    assert!(said.contains(way), "{said}");
    assert!(!said.contains("heimr uninstall"), "{said}");
}

#[test]
fn a_mac_that_never_reported_may_have_an_older_heimr() {
    let world = World::new("unsaid", &trio(), &["Boss", "Desk"]);
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    let way = format!("heimr machine rename Desk Studio --follow {NEEDS_NEWER}");
    assert!(said.contains(&way), "{said}");
}

#[test]
fn a_mac_whose_report_is_gone_may_have_an_older_heimr() {
    let world = two_controlled("unsaid-gone");
    world.git("origin.git", &["branch", "-D", "heimr/reports/Desk"]);
    world.without_files_of("Boss", "Desk");
    let said = world.works("Boss", &["fleet", "remove", "Desk", "--yes"]);
    let way = "heimr remote off heimr uninstall A heimr there that is older than 0.4.0 does not support the second one; heimr agent uninstall removes its agent";
    assert!(said.contains(way), "{said}");
}

#[test]
fn a_mac_follows_a_rename_made_on_another() {
    let world = two_controlled("other");
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(
        said.contains("On Desk, once the new name is published, run these two: heimr sync heimr machine rename Desk Studio"),
        "{said}"
    );
    assert!(!said.contains("0.4.0"), "{said}");
    world.works("Boss", &["commit", "--push"]);
    let (_, said) = world.agent_runs("Desk");
    assert!(said.contains("machine rename Desk <new name>"), "{said}");
    let follow = "heimr machine rename Desk Studio --follow";
    let said = world.works("Desk", &["sync"]);
    assert!(said.contains(follow), "{said}");
    let (code, said) = world.heimr("Desk", &["apply", "--all", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(follow), "{said}");
    let named = ["--machine", "Desk", "machine", "rename"];
    world.works("Desk", &[&named[..], &["Desk", "Studio", "--yes"]].concat());
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    desk_is_studio(&world);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    studio_reports(&world);
    assert!(world.branches().contains("heimr/reports/Desk"));
    let web = "https://git.example";
    let gone = ["fleet", "remove", "Desk", "--web", web, "--yes"];
    let said = world.works("Boss", &gone);
    assert!(
        said.contains("Reports and requests of Desk have been removed."),
        "{said}"
    );
    assert!(!world.fleet_notes().contains(web));
    assert_eq!(world.branches(), "heimr/reports/Studio\nmain");
    studio_reports(&world);
}

#[test]
fn a_rename_made_on_another_mac_keeps_what_this_one_remembers() {
    for looks in [&["status"][..], &["diff"], &["plan"]] {
        let world = World::new("memory", &trio(), &["Boss", "Desk"]);
        world.put(&format!("{REPO}/files/home/.both"), "shared\n");
        world.put(&format!("{REPO}/files/machines/Desk/.both"), "desk\n");
        world.works("Desk", &["commit", "--push"]);
        world.works("Desk", &["apply", "--all", "--yes"]);
        world.put("Desk/.own", "changed here\n");
        world.put("Desk/.both", "shared\n");
        world.works("Boss", &["sync"]);
        world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
        world.works("Boss", &["commit", "--push"]);
        if looks == ["status"] {
            world.works("Desk", &["sync"]);
        } else {
            world.works("Desk", &["sync", "--no-status"]);
            world.works("Desk", looks);
        }
        world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
        world.put("Desk/name", "Studio");
        let said = world.works("Desk", &["status"]);
        assert!(said.contains("2 to capture"), "{looks:?}: {said}");
        world.heimr("Desk", &["apply", "--yes"]);
        assert_eq!(world.read("Desk/.own"), "changed here\n", "{looks:?}");
        assert_eq!(world.read("Desk/.both"), "shared\n", "{looks:?}");
    }
}

fn edited(world: &World, mac: &str, from: &str, to: &str) {
    let config = world.config(mac);
    assert!(config.contains(from), "{from:?}: {config}");
    let at = format!("{mac}/.config/heimr/repo/heimr.toml");
    world.put(&at, &config.replacen(from, to, 1));
}

fn stopped(world: &World, mac: &str, args: &[&str]) -> String {
    let (code, said) = world.heimr(mac, args);
    assert_eq!(code, 1, "{said}");
    words(&said)
}

#[test]
fn a_section_renamed_there_and_changed_here_names_the_way_that_keeps_one() {
    let world = World::new("met", &trio(), &["Boss", "Desk"]);
    renamed_by_hand(
        &world,
        "Boss",
        &["machine", "rename", "Desk", "Studio", "--yes"],
    );
    world.works("Boss", &["commit", "--push"]);
    edited(&world, "Desk", "me@desk", "you@desk");
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    assert!(
        said.contains("[machine.Desk] looks renamed to [machine.Studio] on origin/main"),
        "{said}"
    );
    assert!(said.contains("again in machine:Studio"), "{said}");
    assert!(!said.contains("--prefer local"), "{said}");
    assert!(!said.contains("other entries"), "{said}");
    for step in [
        "sync --prefer remote",
        "machine rename Desk Studio",
        "merge.renames=false rebase -s recursive",
    ] {
        assert!(said.contains(step), "{step}: {said}");
    }
    world.works("Desk", &["sync", "--prefer", "remote"]);
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    let config = world.config("Desk");
    assert!(config.contains("[machine.Studio]"), "{config}");
    assert!(!config.contains("[machine.Desk]"), "{config}");
}

#[test]
fn a_section_renamed_here_and_changed_there_names_the_way_that_keeps_one() {
    let world = World::new("met-here", &trio(), &["Boss", "Desk"]);
    edited(&world, "Boss", "me@desk", "you@desk");
    edited(
        &world,
        "Boss",
        MANAGE,
        &format!("{MANAGE}services = false\n"),
    );
    world.works("Boss", &["commit", "--push"]);
    renamed_by_hand(
        &world,
        "Desk",
        &["machine", "rename", "Desk", "Studio", "--yes"],
    );
    edited(
        &world,
        "Desk",
        MANAGE,
        &format!("{MANAGE}services = true\n"),
    );
    world.put("Desk/name", "Studio");
    let keep = ["machine", "rename", "Studio", "Desk", "--keep"];
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    let back = "the rename to [machine.Studio] was reverted, and this Mac was [machine.Desk]";
    assert!(
        said.contains(back) && said.contains(&keep.join(" ")),
        "{said}"
    );
    world.works("Desk", &keep);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    assert!(said.contains("by this Mac's commits"), "{said}");
    assert!(said.contains("heimr sync --prefer local"), "{said}");
    assert!(!said.contains("--prefer remote"), "{said}");
    assert!(said.contains("decides the other entries"), "{said}");
    world.works("Desk", &["sync", "--prefer", "local"]);
    let config = world.config("Desk");
    assert!(config.contains("[machine.Studio]"), "{config}");
    assert!(!config.contains("[machine.Desk]"), "{config}");
}

fn with_a_profile(name: &str) -> World {
    let office = "[profile.office]\nssh = \"me@{name}\"\n\n[manage]";
    let config = trio().replace("[manage]", office);
    let config = config.replace(
        "[machine.Boss]\n",
        "[machine.Boss]\nprofiles = [\"office\"]\n",
    );
    World::new(name, &config, &["Boss", "Desk"])
}

#[test]
fn two_sections_for_one_profile_say_how_to_make_one_of_them() {
    let world = with_a_profile("both");
    renamed_by_hand(
        &world,
        "Boss",
        &["profile", "rename", "office", "work", "--yes"],
    );
    world.works("Boss", &["commit", "--push"]);
    edited(&world, "Desk", "me@{name}", "you@{name}");
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    assert!(
        said.contains("[profile.office] looks renamed to [profile.work] on origin/main"),
        "{said}"
    );
    assert!(!said.contains("machine rename"), "{said}");
    world.works("Desk", &["sync", "--prefer", "local"]);
    let (code, said) = world.heimr("Desk", &["profile", "rename", "office", "work", "--yes"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("[profile.work] is already in"), "{said}");
    assert!(said.contains("heimr profile remove office"), "{said}");
    world.works("Desk", &["profile", "remove", "office", "--yes"]);
}

#[test]
fn a_profile_assigned_here_and_renamed_there_names_a_way_out() {
    let world = with_a_profile("assigned");
    renamed_by_hand(
        &world,
        "Boss",
        &["profile", "rename", "office", "work", "--yes"],
    );
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["profile", "assign", "office", "Desk"]);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    assert!(said.contains("office looks renamed to work"), "{said}");
    assert!(said.contains("heimr profile rename office work"), "{said}");
    world.works("Desk", &["profile", "rename", "office", "work", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    let config = world.config("Desk");
    assert_eq!(config.matches("profiles = [\"work\"]").count(), 2);
    assert!(!config.contains("office"), "{config}");
}

#[test]
fn a_profile_assigned_here_and_removed_there_names_a_way_out() {
    let world = with_a_profile("dropped");
    let gone = ["profile", "remove", "office", "--unassign", "--yes"];
    world.works("Boss", &gone);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["profile", "assign", "office", "Desk"]);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    let way = "heimr profile unassign office Desk";
    assert!(said.contains(way), "{said}");
    world.works("Desk", &["profile", "unassign", "office", "Desk"]);
    world.works("Desk", &["commit", "--push"]);
    assert!(!world.config("Desk").contains("office"));
}

#[test]
fn a_profile_assigned_there_and_gone_here_names_a_way_out() {
    for (does, way) in [
        (
            &["rename", "office", "work", "--yes"][..],
            &["rename", "work", "office"][..],
        ),
        (
            &["remove", "office", "--unassign", "--yes"],
            &["add", "office"],
        ),
    ] {
        let world = with_a_profile("there");
        world.works("Boss", &["profile", "assign", "office", "Desk"]);
        world.works("Boss", &["commit", "--push"]);
        let does = [&["profile"][..], does].concat();
        if does[1] == "rename" {
            renamed_by_hand(&world, "Desk", &does);
        } else {
            world.works("Desk", &does);
        }
        let said = stopped(&world, "Desk", &["commit", "--push"]);
        let named = format!("heimr profile {}", way.join(" "));
        assert!(said.contains(&named), "{said}");
        let yes = if way[0] == "rename" {
            &["--yes"][..]
        } else {
            &[]
        };
        world.works("Desk", &[&["profile"][..], way, yes].concat());
        world.works("Desk", &["commit", "--push"]);
        assert!(world.config("Desk").contains("[profile.office]"));
    }
}

#[test]
fn a_new_computer_name_needs_no_word_about_it() {
    let world = two_controlled("computer");
    world.put("Desk/name", "Studio");
    let said = world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(!said.contains("scutil"), "{said}");
    assert!(said.contains(" heimr commit --push "), "{said}");
    let said = world.works("Desk", &["status"]);
    assert!(
        said.contains("Everything in sync on Studio (1 entry)"),
        "{said}"
    );
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    assert!(said.contains(" Studio commit "), "{said}");
}

#[test]
fn a_report_that_cannot_be_taken_back_now_goes_with_the_next_run() {
    let world = two_controlled("offline");
    let (origin, away) = (world.dir.join("origin.git"), world.dir.join("away.git"));
    std::fs::rename(&origin, &away).unwrap();
    let args = ["machine", "rename", "Desk", "Studio", "--yes"];
    let said = world.works("Desk", &args);
    assert!(
        said.contains("the last report remains in the repository"),
        "{said}"
    );
    std::fs::rename(&away, &origin).unwrap();
    let said = world.works("Desk", &args);
    assert!(
        said.contains("the report for the controlling Mac"),
        "{said}"
    );
    desk_is_studio(&world);
    let said = world.works("Boss", &["fleet", "status"]);
    assert!(said.contains("stopped reporting"), "{said}");
}

fn with_an_open_request(name: &str) -> World {
    let world = two_controlled(name);
    world.put("Boss/.config/heimr/repo/files/machines/Desk/.own", "new\n");
    world.works("Boss", &["commit", "--push", "-m", "new"]);
    let key = world.at("control");
    let apply = ["fleet", "apply", "--machines", "Desk", "--key", &key];
    world.works("Boss", &[&apply[..], &["--wait", "0", "--yes"]].concat());
    world
}

const OPEN_REQUEST: &str = "send it again once Studio has reported";
const REFUSED_FOR_THE_NAME: &str = "the repository here did not pass the agent's checks";

#[test]
fn a_rename_names_the_open_request_for_a_mac_it_does_not_trust() {
    let world = with_an_open_request("open-untrusted");
    let boss = "Boss/.config/heimr/repo";
    let kept = world.dir.join("Boss/Library/Application Support/heimr");
    let trusts_nobody = || {
        for file in std::fs::read_dir(&kept).unwrap().flatten() {
            if file.file_name().to_string_lossy().starts_with("fleet-") {
                std::fs::remove_file(file.path()).unwrap();
            }
        }
    };
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    for refs in [vec!["refs/heimr"], vec!["refs/heimr", "refs/remotes"]] {
        trusts_nobody();
        world.git(boss, &["fetch", "--quiet"]);
        for prefix in &refs {
            let listed = world.git(boss, &["for-each-ref", "--format=%(refname)", prefix]);
            for name in listed.lines().filter(|name| name.ends_with("requests")) {
                world.git(boss, &["update-ref", "-d", name]);
            }
        }
        let said = world.works("Boss", &rename);
        let named = said.contains("request the apply for Desk, valid until ");
        assert_eq!(named, refs.len() == 1, "{said}");
        world.git(boss, &["reset", "--quiet", "--hard"]);
        world.git(boss, &["clean", "--quiet", "-fd"]);
    }
}

#[test]
fn a_rename_names_the_open_request_that_stays_behind() {
    let world = with_an_open_request("open-request");
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(
        said.contains("request the apply for Desk, valid until "),
        "{said}"
    );
    assert!(said.contains(OPEN_REQUEST), "{said}");
    let until = "runs there only until the new name is published";
    assert!(said.contains(until), "{said}");
    world.works("Boss", &["commit", "--push", "-m", "name"]);
    world.agent_runs("Desk");
    let log = world.remote_log("Desk");
    assert!(log.contains(REFUSED_FOR_THE_NAME), "{log}");
}

#[test]
fn a_rename_that_follows_the_other_mac_names_the_open_request_it_takes_out() {
    let world = with_an_open_request("dropped-request");
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    world.works("Desk", &["sync"]);
    world.works("Desk", &rename);
    world.works(
        "Desk",
        &["--machine", "Studio", "commit", "--push", "-m", "name"],
    );
    world.works("Boss", &["sync"]);
    let said = world.works("Boss", &rename);
    assert!(said.contains("does not reach Studio"), "{said}");
    assert!(said.contains(OPEN_REQUEST), "{said}");
    let left = world.git("origin.git", &["ls-tree", "-r", "--name-only", "requests"]);
    assert_eq!(left, "");
}

#[test]
fn a_rename_says_nothing_about_a_request_that_was_answered() {
    let world = with_an_open_request("answered-request");
    world.agent_runs("Desk");
    let log = world.remote_log("Desk");
    assert!(log.contains("apply from control"), "{log}");
    assert!(!log.contains(REFUSED_FOR_THE_NAME), "{log}");
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(said.contains("the report key trusted for Desk"), "{said}");
    assert!(!said.contains(OPEN_REQUEST), "{said}");
}

#[test]
fn a_name_that_differs_only_in_case_is_renamed_once() {
    let world = World::new("case", &trio(), &["Desk"]);
    let args = ["machine", "rename", "Desk", "DESK", "--yes"];
    let said = world.works("Desk", &args);
    assert!(
        said.contains("[machine.Desk] becomes [machine.DESK]"),
        "{said}"
    );
    let folder = std::fs::read_dir(world.dir.join(REPO).join("files/machines")).unwrap();
    let names: Vec<_> = folder.flatten().map(|f| f.file_name()).collect();
    assert_eq!(names, ["DESK"]);
    world.works("Desk", &["--machine", "DESK", "commit"]);
    let listed = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD"]);
    let (note, listed) = listed.split_once('\n').unwrap();
    assert!(note.starts_with(".heimr/renames/0001-"), "{note}");
    assert_eq!(listed, "files/machines/DESK/.own\nheimr.toml");
    let said = world.works("Desk", &args);
    assert!(
        said.contains("Nothing is left under the name Desk"),
        "{said}"
    );
}

#[test]
fn a_folder_elsewhere_moves_in_a_repository_below_the_top() {
    let config = format!("files.dir = \"home files\"\n\n{}", trio());
    let world = World::new("below", "", &["Desk"]);
    world.git(REPO, &["rm", "--quiet", "-r", "."]);
    let sub = format!("{REPO}/macs");
    world.put(&format!("{sub}/heimr.toml"), &config);
    let old = format!("{sub}/machines/Desk");
    let new = format!("{sub}/machines/Studio");
    world.put(&format!("{old}/.a b"), "one\n");
    world.put(&format!("{old}/.config/ü"), "two\n");
    world.git(REPO, &["add", "macs"]);
    world.git(REPO, &["commit", "--quiet", "-m", "move"]);
    world.put(&format!("{old}/.new"), "not in git yet\n");
    world.put(&format!("{old}/.a b"), "changed\n");
    let repo = world.at(&sub);
    world.works(
        "Desk",
        &[
            "--repo", &repo, "machine", "rename", "Desk", "Studio", "--yes",
        ],
    );
    assert_eq!(world.read(&format!("{new}/.new")), "not in git yet\n");
    let state = world.git(REPO, &["-c", "core.quotePath=false", "status", "--short"]);
    assert!(state.contains("RM \"macs/machines/Desk/.a b\""), "{state}");
    let as_studio = ["--repo", &repo, "--machine", "Studio", "commit"];
    world.works("Desk", &as_studio);
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let listed = world.git(
        REPO,
        &[
            "-c",
            "core.quotePath=false",
            "ls-tree",
            "-r",
            "--name-only",
            "HEAD",
        ],
    );
    let (note, listed) = listed.split_once('\n').unwrap();
    assert!(note.starts_with("macs/.heimr/renames/0001-"), "{note}");
    assert_eq!(
        listed,
        "macs/heimr.toml\nmacs/machines/Studio/.a b\nmacs/machines/Studio/.config/ü\nmacs/machines/Studio/.new"
    );
}

#[test]
fn a_commit_after_a_removal_takes_the_files_out_too() {
    let world = World::new("gone", &trio(), &["Desk"]);
    world.put(&format!("{REPO}/files/machines/Mini/.own"), "mini\n");
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "mini"]);
    std::fs::remove_dir_all(world.dir.join(REPO).join("files/machines/Mini")).unwrap();
    let said = world.works("Desk", &["machine", "remove", "Mini", "--yes"]);
    assert!(!said.contains("Trash"), "{said}");
    world.works("Desk", &["commit"]);
    let listed = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(listed, "files/machines/Desk/.own\nheimr.toml");
}

#[test]
fn an_unfinished_rebase_stops_the_rename() {
    let world = World::new("rebase", &trio(), &["Desk"]);
    std::fs::create_dir_all(world.dir.join(REPO).join(".git/rebase-merge")).unwrap();
    let before = world.config("Desk");
    let (code, said) = world.heimr("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("a rebase is not finished"), "{said}");
    let finish = "-c merge.renames=false rebase --continue";
    assert!(said.contains(finish), "{said}");
    assert_eq!(world.config("Desk"), before);
}

#[test]
fn a_question_in_a_terminal_decides() {
    let world = World::new("asks", &trio(), &["Desk"]);
    let rename = ["machine", "rename", "Mini", "Studio"];
    let (code, said) = world.heimr("Desk", &rename);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("heimr machine rename Mini Studio --yes"),
        "{said}"
    );
    let (code, said) = world.in_a_terminal("Desk", &rename, "n\n");
    assert_eq!(code, 2, "{said}");
    assert!(world.config("Desk").contains("[machine.Mini]"));
    let (code, said) = world.in_a_terminal("Desk", &rename, "y\n");
    assert_eq!(code, 0, "{said}");
    assert!(world.config("Desk").contains("[machine.Studio]"));
    if std::env::var_os("HEIMR_SHOW").is_some() {
        println!("{said}");
    }
}

#[test]
fn json_is_there_for_both_lists_and_nowhere_else() {
    let config = trio().replace(
        "[machine.Mini]\n",
        "[machine.Mini]\nprofiles = [\"office\"]\n\n[profile.office]\n",
    );
    let world = World::new("json", &config, &["Desk"]);
    for (group, count) in [("machine", 3), ("profile", 1)] {
        let (code, said) = world.heimr("Desk", &[group, "list", "--json"]);
        assert_eq!(code, 0, "{said}");
        let list: serde_json::Value = serde_json::from_str(&said).unwrap();
        assert_eq!(list.as_array().unwrap().len(), count, "{said}");
        let (code, said) = world.heimr("Desk", &[group, "add", "New", "--json"]);
        assert_eq!(code, 2, "{said}");
        assert_eq!(world.config("Desk"), config);
    }
}

#[test]
fn a_mac_that_is_gone_for_good_leaves_nothing_behind() {
    let world = two_controlled("leave");
    let own = world
        .dir
        .join("Boss/.config/heimr/repo/files/machines/Desk");
    std::fs::remove_dir_all(own).unwrap();
    let before = world.config("Boss");
    let remove = ["fleet", "remove", "Desk"];
    let (code, said) = world.heimr("Boss", &remove);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("heimr fleet remove Desk --yes"), "{said}");
    assert_eq!(world.config("Boss"), before);
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
    assert!(world.fleet_notes().contains("Desk"));

    let said = world.works("Boss", &["fleet", "remove", "Desk", "--yes"]);
    assert!(said.contains("no longer count"), "{said}");
    assert!(
        said.contains("Desk has not reported that remote control is off there"),
        "{said}"
    );
    assert!(
        said.contains(
            "If Desk is still in use and no other Mac controls it, run these two there: heimr remote off heimr uninstall"
        ),
        "{said}"
    );
    assert_eq!(world.branches(), "main");
    assert!(!world.fleet_notes().contains("Desk"));
    assert!(!world.config("Boss").contains("Desk"));
    assert!(world.config("Boss").contains("[machine.Mini]"));

    let (code, said) = world.heimr("Boss", &["fleet", "remove", "Desk", "--yes"]);
    assert_eq!(code, 4, "{said}");
    assert!(said.contains("there is no machine Desk"), "{said}");
}

#[test]
fn a_mac_that_is_only_a_section_or_this_one_is_not_ended() {
    let world = two_controlled("section");
    let before = world.config("Boss");
    let (code, said) = world.heimr("Boss", &["fleet", "remove", "Mini", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("heimr machine remove Mini"), "{said}");
    let (code, said) = world.heimr("Boss", &["fleet", "remove", "Boss", "--yes"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("is this Mac"), "{said}");
    let (code, said) = world.heimr("Boss", &["fleet", "remove", "Desk", "Nobody", "--yes"]);
    assert_eq!(code, 4, "{said}");
    assert_eq!(world.config("Boss"), before);
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
}

#[test]
fn an_end_without_the_remote_is_finished_by_a_second_run() {
    let world = two_controlled("later");
    let (origin, away) = (world.dir.join("origin.git"), world.dir.join("away.git"));
    std::fs::rename(&origin, &away).unwrap();
    let remove = ["fleet", "remove", "Desk", "--keep-section", "--yes"];
    let (code, said) = world.heimr("Boss", &remove);
    assert_eq!(code, 1, "{said}");
    assert!(world.fleet_notes().contains("Desk"), "{said}");
    std::fs::rename(&away, &origin).unwrap();
    world.works("Boss", &remove);
    assert_eq!(world.branches(), "main");
    assert!(!world.fleet_notes().contains("Desk"));
    assert!(world.config("Boss").contains("[machine.Desk]"));
}

fn backticked<'a>(said: &'a str, start: &str) -> Vec<&'a str> {
    let command = said.split('`').skip(1).step_by(2);
    let found = command.into_iter().find(|c| c.starts_with(start));
    let found = found.unwrap_or_else(|| panic!("no {start} in {said}"));
    found.split(' ').skip(1).collect()
}

const ELSE: &str = "SHA256:B1UkLilHVdhdyZx/yDzoBC2IKwr52hKcyxM9SrxNy98";

#[test]
fn the_way_out_of_a_trust_left_under_the_new_name_works() {
    let world = two_controlled("leftover");
    let config = world.config("Boss");
    let more = format!("{config}\n[machine.Studio]\n");
    world.put("Boss/.config/heimr/repo/heimr.toml", &more);
    world.works("Boss", &["fleet", "trust", "Studio", ELSE]);
    world.put("Boss/.config/heimr/repo/heimr.toml", &config);
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    let (code, said) = world.heimr("Boss", &rename);
    assert_eq!(code, 1, "{said}");
    assert_eq!(world.config("Boss"), config);
    let mut help = backticked(&said, "heimr fleet ");
    if help[1] == "remove" {
        help.push("--yes");
    }
    world.works("Boss", &help);
    world.works("Boss", &rename);
    let notes = world.fleet_notes();
    assert!(!notes.contains(ELSE) && notes.contains("Studio"), "{notes}");
}

#[test]
fn the_command_a_refused_removal_names_takes_the_mac_out() {
    let world = two_controlled("named");
    let own = world
        .dir
        .join("Boss/.config/heimr/repo/files/machines/Desk");
    std::fs::remove_dir_all(own).unwrap();
    let (code, said) = world.heimr("Boss", &["machine", "remove", "Desk", "--yes"]);
    assert_eq!(code, 1, "{said}");
    let line = said.lines().map(str::trim);
    let mut lines = line.filter_map(|l| l.strip_prefix("heimr fleet remove "));
    let name = lines.next().unwrap();
    world.works("Boss", &["fleet", "remove", name, "--yes"]);
    assert!(!world.config("Boss").contains("Desk"));
}

const HELD: &str = "the last commit holds all of it";
const OPEN: &str = "the last commit does not hold all of it";
const IGNORED: &str = "`heimr commit` leaves that out";

#[test]
fn a_removal_only_promises_what_the_last_commit_holds() {
    let world = World::new("holds", &trio(), &["Desk"]);
    let plan = |args: &[&str]| {
        let (code, said) = world.heimr("Desk", args);
        assert_eq!(code, 2, "{said}");
        let said = words(&said);
        [HELD, OPEN, IGNORED].map(|text| said.contains(text))
    };
    let machine = ["machine", "remove", "Mini"];
    let folder = format!("{REPO}/files/machines/Mini");
    assert_eq!(plan(&machine), [true, false, false]);
    world.put(&format!("{folder}/new ü.txt"), "new\n");
    assert_eq!(plan(&machine), [false, true, false], "a new file");
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "more"]);
    assert_eq!(plan(&machine), [true, false, false], "committed");
    world.put(&format!("{folder}/new ü.txt"), "changed\n");
    assert_eq!(plan(&machine), [false, true, false], "a changed file");
    world.git(REPO, &["checkout", "--quiet", "--", "."]);
    world.put(&format!("{REPO}/.gitignore"), "secret*\n");
    world.put(&format!("{folder}/secrets/key"), "s\n");
    assert_eq!(plan(&machine), [false, false, true], "an ignored file");
    let config = world.config("Desk");
    let more = format!("{config}\n[machine.New]\n");
    world.put(&format!("{REPO}/heimr.toml"), &more);
    let new = ["machine", "remove", "New"];
    assert_eq!(plan(&new), [false, false, false], "an empty section");
    let more = format!("{more}ssh = \"me@new\"\n");
    world.put(&format!("{REPO}/heimr.toml"), &more);
    assert_eq!(plan(&new), [false, true, false], "an open section");
}

#[test]
fn a_profile_that_was_never_committed_is_not_promised_back() {
    let world = World::new("profile", &trio(), &["Desk"]);
    let remove = ["profile", "remove", "work", "--unassign"];
    let config = world.config("Desk");
    let with = |list: &str| {
        let mini = format!("[machine.Mini]\nprofiles = [{list}]\n");
        config.replace("[machine.Mini]\n", &mini) + "\n[profile.work]\n"
    };
    let toml = format!("{REPO}/heimr.toml");
    world.put(&toml, &with("\"work\""));
    let (code, said) = world.heimr("Desk", &remove);
    assert_eq!(code, 2, "{said}");
    assert!(!said.contains(HELD) && said.contains(OPEN), "{said}");
    world.put(&toml, &with(""));
    world.git(REPO, &["commit", "--quiet", "-am", "profile"]);
    let (_, said) = world.heimr("Desk", &remove);
    assert!(said.contains(HELD), "{said}");
    world.put(&toml, &with("\"work\""));
    let (_, said) = world.heimr("Desk", &remove);
    assert!(!said.contains(HELD) && said.contains(OPEN), "{said}");
}

#[test]
fn a_removal_below_the_top_of_a_repository_sees_open_files() {
    let world = World::new("deeper", &trio(), &["Desk"]);
    let sub = format!("{REPO}/macs");
    world.put(&format!("{sub}/heimr.toml"), &trio());
    let file = format!("{sub}/files/machines/Mini/.own");
    world.put(&file, "mini\n");
    world.git(REPO, &["add", "macs"]);
    world.git(REPO, &["commit", "--quiet", "-m", "below"]);
    let repo = world.at(&sub);
    let remove = ["--repo", &repo, "machine", "remove", "Mini"];
    let (_, said) = world.heimr("Desk", &remove);
    assert!(said.contains(HELD), "{said}");
    world.put(&file, "changed\n");
    let (_, said) = world.heimr("Desk", &remove);
    assert!(!said.contains(HELD) && said.contains(OPEN), "{said}");
}

#[test]
fn a_mac_still_under_its_old_name_is_not_called_silent() {
    let world = two_controlled("behind");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    for args in [&["fleet", "status"][..], &["fleet", "report"]] {
        let (_, said) = world.heimr("Boss", args);
        assert!(said.contains("still reports as Desk"), "{args:?}: {said}");
        assert!(
            said.contains("heimr machine rename Desk Studio"),
            "{args:?}: {said}"
        );
        assert!(!said.contains("deleted"), "{args:?}: {said}");
    }
    let begun = std::time::Instant::now();
    let (_, said) = world.heimr("Boss", &["fleet", "doctor", "Studio"]);
    assert!(said.contains("Studio receives no request"), "{said}");
    assert!(begun.elapsed().as_secs() < 60, "{said}");
    assert!(said.contains("No doctor request sent"), "{said}");

    world.works("Desk", &["sync"]);
    let named = ["--machine", "Desk", "machine", "rename"];
    let said = world.works("Desk", &[&named[..], &["Desk", "Studio", "--yes"]].concat());
    assert!(!said.contains("On the Mac that controls"), "{said}");
    assert!(
        said.contains("shows it as Studio in heimr fleet status"),
        "{said}"
    );
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    assert!(said.contains("stopped reporting as Desk"), "{said}");
    assert!(!said.contains("deleted"), "{said}");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    studio_reports(&world);
    assert!(
        !world.fleet_notes().contains("renamed"),
        "{}",
        world.fleet_notes()
    );
}

#[test]
fn a_deleted_report_is_still_named_after_a_rename() {
    let world = two_controlled("deleted");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    let mut notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    let seen = notes["seen"]["Studio"].as_u64().unwrap();
    notes["seen"]["Studio"] = (seen + 100).into();
    world.put(&world.fleet_file(), &notes.to_string());
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    assert!(!said.contains("another key"), "{said}");
    assert!(said.contains("was removed without"), "{said}");
    world.git("origin.git", &["branch", "-D", "heimr/reports/Desk"]);
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    assert!(!said.contains("still reports as"), "{said}");
    assert!(said.contains("not trusted"), "{said}");
}

#[test]
fn a_new_mac_under_the_old_name_is_not_called_a_deleted_report() {
    let world = two_controlled("taken-name");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk"]);
    world.works("Boss", &["commit", "--push"]);
    let origin = world.at("origin.git");
    world.put("New/name", "Desk");
    world.put("New/store.plist", EMPTY);
    world.works("New", &["init", &origin]);
    world.works("New", &["agent", "install"]);
    let public = world.at("control.pub");
    let allow = ["remote", "allow", "--mode", "settings", "--key", &public];
    let (code, said) = world.in_a_terminal("New", &allow, "y\n");
    assert_eq!(code, 0, "{said}");
    let (code, said) = world.agent_runs("New");
    assert_eq!(code, 0, "{said}");
    for _ in 0..2 {
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        let said = words(&said);
        assert!(!said.contains("deleted"), "{said}");
        assert!(said.contains("as when a new Mac takes that name"), "{said}");
        let way =
            "heimr sync and then heimr machine rename Desk Studio --follow on the renamed Mac";
        assert!(said.contains(way), "{said}");
        assert!(said.contains("a key not trusted yet"), "{said}");
    }
    let (_, said) = world.heimr("Boss", &["fleet", "doctor", "Studio"]);
    assert!(said.contains("Studio receives no request"), "{said}");
}

#[test]
fn a_mac_renamed_there_first_is_not_called_deleted_before_its_next_report() {
    let world = two_controlled("there-first");
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    world.works("Desk", &rename);
    world.works("Desk", &["commit", "--push"]);
    world.works("Boss", &["sync"]);
    world.works("Boss", &rename);
    for _ in 0..2 {
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        assert!(!said.contains("deleted"), "{said}");
        assert!(said.contains("nothing has come as Studio yet"), "{said}");
    }
    assert_eq!(world.agent_runs("Desk").0, 0);
    studio_reports(&world);
    world.git("origin.git", &["branch", "-D", "heimr/reports/Studio"]);
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    assert!(said.contains("may have deleted it"), "{said}");
}

#[test]
fn a_second_rename_before_the_next_report_is_not_called_a_deleted_report() {
    for (name, last) in [("twice", "Atelier"), ("and-back", "Desk")] {
        let world = two_controlled(name);
        let rename = |mac: &str, old: &str, new: &str| {
            world.works(mac, &["machine", "rename", old, new, "--yes"]);
        };
        rename("Desk", "Desk", "Studio");
        world.works("Desk", &["commit", "--push"]);
        world.works("Boss", &["sync"]);
        rename("Boss", "Desk", "Studio");
        rename("Boss", "Studio", last);
        world.works("Boss", &["commit", "--push"]);
        let command = format!("heimr machine rename Studio {last}");
        for shown in ["stopped reporting as Desk", "still reports as Studio"] {
            for _ in 0..2 {
                let (_, said) = world.heimr("Boss", &["fleet", "status"]);
                assert!(!said.contains("deleted"), "{said}");
                assert!(said.contains(shown), "{said}");
                assert!(said.contains(&command), "{said}");
            }
            let (_, said) = world.agent_runs("Desk");
            assert!(said.contains(" Studio commit "), "{said}");
        }
        world.works("Desk", &["sync"]);
        let there = ["--machine", "Studio", "machine", "rename"];
        world.works("Desk", &[&there[..], &["Studio", last, "--yes"]].concat());
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        assert!(!said.contains("deleted"), "{said}");
        assert!(said.contains("stopped reporting as Studio"), "{said}");
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        world.heimr("Boss", &["fleet", "status"]);
        let notes = world.fleet_notes();
        assert!(!notes.contains("renamed"), "{notes}");
        world.git(
            "origin.git",
            &["branch", "-D", &format!("heimr/reports/{last}")],
        );
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        assert!(said.contains("may have deleted it"), "{said}");
    }
}

#[test]
fn a_rename_made_on_a_third_mac_names_what_is_left_for_the_controlling_one() {
    let world = World::new("third", &trio(), &["Boss", "Desk", "Mini"]);
    world.put("Desk/.ssh/authorized_keys", "# mine\n");
    world.works("Desk", &["apply", "--all", "--yes"]);
    world.controlled();
    world.works("Mini", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Mini", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let named = ["--machine", "Desk", "machine", "rename"];
    let said = world.works("Desk", &[&named[..], &["Desk", "Studio", "--yes"]].concat());
    let there = "If another Mac made the change, run these two on the one that controls this Mac: heimr sync heimr machine rename Desk Studio";
    assert!(said.contains(there), "{said}");
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["sync"]);
    let (_, said) = world.heimr("Boss", &["fleet", "status"]);
    assert!(said.contains("a key not trusted yet"), "{said}");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    studio_reports(&world);
}

#[test]
fn a_mac_that_was_removed_elsewhere_can_take_back_its_last_run() {
    let world = World::new("left", &trio(), &["Boss", "Desk"]);
    world.works("Desk", &["apply", "--all", "--yes"]);
    assert_eq!(world.read("Desk/.own"), "own\n");
    world.without_files_of("Boss", "Desk");
    world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let (code, said) = world.heimr("Desk", &["apply", "--all", "--yes"]);
    assert_eq!(code, 1, "{said}");
    world.works("Desk", &["undo", "--yes"]);
    assert!(!world.dir.join("Desk/.own").exists());
    assert!(!world.config("Desk").contains("[machine.Desk]"));
}

#[test]
fn a_removal_of_this_mac_can_be_committed_under_its_old_name() {
    for by_option in [false, true] {
        let world = World::new("own-name", "[machine.Air]\n\n[machine.Mini]\n", &["Air"]);
        world.without_files_of("Air", "Air");
        let run = |args: &[&str]| {
            if by_option {
                return world.heimr("Air", &[&["--machine", "Air"], args].concat());
            }
            let out = world
                .command("Air", env!("CARGO_BIN_EXE_heimr"))
                .env("HEIMR_MACHINE", "Air")
                .args(args)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            (out.status.code().unwrap_or(-1), text(&out))
        };
        let (code, said) = run(&["machine", "remove", "Air", "--yes"]);
        assert_eq!(code, 0, "{said}");
        let (code, said) = run(&["status"]);
        assert_eq!(code, 1, "{said}");
        let (code, said) = run(&["commit", "--push"]);
        assert_eq!(code, 0, "{said}");
        assert!(said.contains("no [machine.Air] section"), "{said}");
        let pushed = world.git("origin.git", &["show", "main:heimr.toml"]);
        assert_eq!(pushed, "[machine.Mini]");
    }
}

#[test]
fn files_remove_names_the_copies_that_exist_nowhere_else() {
    let world = World::new("only-copies", &trio(), &["Desk"]);
    for (name, content) in [("init.lua", "one\n"), ("lua/x.lua", "x\n")] {
        world.put(&format!("Desk/.config/nvim/{name}"), content);
    }
    let copies = "files/home/.config/nvim";
    let at = |name: &str| format!("{REPO}/{copies}/{name}");
    let asks = |path: &str, lost: &[&str]| {
        for more in [&[][..], &["--to", "shared"]] {
            let args = [&["files", "remove", path][..], more].concat();
            let (code, said) = world.heimr("Desk", &args);
            let said = words(&said);
            assert_eq!(code, 2, "{said}");
            assert!(
                said.contains(&format!("heimr {} --yes", args.join(" "))),
                "{said}"
            );
            let named = lost.join(", ");
            assert_eq!(said.contains("to the Trash"), !lost.is_empty(), "{said}");
            assert!(said.contains(&named), "{named}: {said}");
        }
    };
    let folder = "~/.config/nvim";
    world.works("Desk", &["files", "add", folder, "--yes"]);
    asks(folder, &[]);
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "nvim"]);
    world.put("Desk/.config/nvim/init.lua", "mine\n");
    asks(folder, &[]);
    world.put(&at("init.lua"), "one\ntwo\n");
    world.put(&at("new.lua"), "new\n");
    let lost = [format!("{copies}/init.lua"), format!("{copies}/new.lua")];
    asks(folder, &[&lost[0], &lost[1]]);
    asks("~/.config/nvim/new.lua", &[&lost[1]]);
    asks("~/.config/nvim/init.lua", &[&lost[0]]);
    world.put(&format!("{REPO}/.gitignore"), "new.lua\n");
    let (_, said) = world.heimr("Desk", &["files", "remove", folder]);
    assert!(words(&said).contains("Git ignores it"), "{said}");
    world.put(&at("init.lua"), "one\n");
    world.works("Desk", &["files", "remove", "~/.config/nvim/init.lua"]);
    assert_eq!(world.read("Desk/.config/nvim/init.lua"), "mine\n");
}

#[test]
fn files_remove_in_a_repository_without_a_commit_sees_what_is_only_there() {
    let world = World::new("unborn", &trio(), &["Desk"]);
    let repo = "Desk/fresh";
    world.git("", &["init", "--quiet", repo]);
    world.put(&format!("{repo}/heimr.toml"), &trio());
    for name in [".same", ".other", ".staged"] {
        world.put(&format!("{repo}/files/home/{name}"), "stored\n");
    }
    world.put("Desk/.same", "stored\n");
    world.git(repo, &["add", "files/home/.staged"]);
    let at = world.at(repo);
    let remove = |name: &str| {
        let path = format!("~/{name}");
        world.heimr("Desk", &["--repo", &at, "files", "remove", &path])
    };
    for name in [".other", ".staged"] {
        let (code, said) = remove(name);
        assert_eq!(code, 2, "{said}");
        let why = format!("files/home/{name} is neither in the last commit nor the same");
        assert!(words(&said).contains(&why), "{said}");
        assert_eq!(world.read(&format!("{repo}/files/home/{name}")), "stored\n");
    }
    let (code, said) = remove(".same");
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_commit_under_a_name_the_last_commit_does_not_have_stops() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Mini]\n\n{MANAGE}");
    let world = World::new("mistyped", &config, &["Air"]);
    let repo = "Air/.config/heimr/repo";
    world.put(&format!("{repo}/dots/air/.aaa"), "a\n");
    world.put(&format!("{repo}/heimr.toml"), &format!("# mine\n{config}"));
    let before = world.git(repo, &["rev-parse", "HEAD"]);
    let (code, said) = world.heimr("Air", &["--machine", "Aier", "commit"]);
    assert_eq!(code, 1, "{said}");
    assert!(words(&said).contains("no [machine.Aier] section"), "{said}");
    assert!(
        words(&said).contains("check --machine or HEIMR_MACHINE"),
        "{said}"
    );
    assert_eq!(world.git(repo, &["rev-parse", "HEAD"]), before);
    world.works("Air", &["--machine", "Air", "commit"]);
    let listed = world.git(repo, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(listed.contains("dots/air/.aaa"), "{listed}");

    let renamed = format!("# mine\n{config}").replace("machine.Air", "machine.Studio");
    world.put(&format!("{repo}/heimr.toml"), &renamed);
    world.works("Air", &["--machine", "Air", "commit"]);
    world.put(
        &format!("{repo}/heimr.toml"),
        &config.replace("Air", "Studio"),
    );
    world.works("Air", &["--machine", "Air", "commit"]);
    world.git(repo, &["push", "--quiet", "origin", "HEAD:main"]);
    let (code, said) = world.heimr("Air", &["--machine", "Air", "commit"]);
    assert_eq!(code, 1, "the section went with the last push: {said}");
}

#[test]
fn a_commit_in_a_new_repository_needs_a_name_it_knows() {
    let world = World::new("mistyped-new", &trio(), &["Desk"]);
    world.git("", &["init", "--quiet", "Desk/fresh"]);
    world.put("Desk/fresh/heimr.toml", &trio());
    let at = world.at("Desk/fresh");
    let commit = |name: &str| world.heimr("Desk", &["--repo", &at, "--machine", name, "commit"]);
    let (code, said) = commit("Dsek");
    assert_eq!(code, 1, "{said}");
    let (code, said) = commit("Desk");
    assert_eq!(code, 0, "{said}");
}

#[test]
fn files_remove_sees_a_copy_git_lists_under_another_spelling() {
    let config = format!("files.dir = \"Dots/Home\"\n\n{}", trio());
    let world = World::new("spelling", &trio(), &["Desk"]);
    let refused = |path: &str, copy: &str| {
        let (code, said) = world.heimr("Desk", &["files", "remove", path]);
        assert_eq!(code, 2, "{path}: {said}");
        assert!(words(&said).contains("to the Trash"), "{path}: {said}");
        assert!(std::path::Path::new(&world.at(copy)).exists(), "{path}");
    };
    let home = format!("{REPO}/files/home");
    world.put(&format!("{home}/.config/nvim/New.lua"), "new\n");
    let insensitive =
        std::path::Path::new(&world.at(&format!("{home}/.config/nvim/new.lua"))).exists();
    if insensitive {
        refused(
            "~/.config/nvim/new.lua",
            &format!("{home}/.config/nvim/New.lua"),
        );
    }
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "new"]);
    if insensitive {
        world.works("Desk", &["files", "remove", "~/.config/nvim/new.lua"]);
    }
    let inner = format!("{home}/.vim");
    world.git("", &["init", "--quiet", &inner]);
    world.put(&format!("{inner}/vimrc"), "one\n");
    world.git(&inner, &["add", "vimrc"]);
    world.git(&inner, &["commit", "--quiet", "-m", "vim"]);
    world.git(REPO, &["add", "files/home/.vim"]);
    world.git(REPO, &["commit", "--quiet", "-m", "gitlink"]);
    world.put(&format!("{inner}/vimrc"), "one\ntwo\n");
    refused("~/.vim/vimrc", &format!("{inner}/vimrc"));
    refused("~/.vim", &format!("{inner}/vimrc"));
    if insensitive {
        world.put(&format!("{REPO}/dots/home/.b"), "b\n");
        world.put(&format!("{REPO}/heimr.toml"), &config);
        refused("~/.b", &format!("{REPO}/dots/home/.b"));
    }
}

#[test]
fn a_committed_copy_goes_at_once_whatever_the_index_says() {
    let world = World::new("index", &trio(), &["Desk"]);
    for name in [".kept", ".hidden"] {
        world.put(&format!("{REPO}/files/home/{name}"), "stored\n");
    }
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "two"]);
    let hidden = "files/home/.hidden";
    world.git(REPO, &["update-index", "--assume-unchanged", hidden]);
    world.put(&format!("{REPO}/{hidden}"), "changed\n");
    let (code, said) = world.heimr("Desk", &["files", "remove", "~/.hidden"]);
    assert_eq!(code, 2, "{said}");
    world.put(&format!("{REPO}/.git/index"), "broken");
    let (code, said) = world.heimr("Desk", &["files", "remove", "~/.kept"]);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("Trash"), "{said}");
}

#[test]
fn a_commit_takes_the_folders_of_every_mac() {
    let air = "[machine.Air]\nfiles.dir = \"dots/air\"\n\n";
    let mini = format!("[machine.Mini]\n\n{MANAGE}");
    let world = World::new("every-folder", &format!("{air}{mini}"), &["Air"]);
    let repo = "Air/.config/heimr/repo";
    let put = |name: &str, content: &str| world.put(&format!("{repo}/{name}"), content);
    let gone = |name: &str| {
        std::fs::remove_dir_all(world.at(&format!("{repo}/{name}"))).unwrap();
    };
    let has = |name: &str| {
        world.works("Air", &["--machine", "Mini", "commit"]);
        let listed = world.git(repo, &["ls-tree", "-r", "--name-only", "HEAD"]);
        listed.lines().any(|l| l == name)
    };
    put(".gitignore", ".bbb\n");
    put("dots/air/.bbb", "b\n");
    put("dots/machines/Air/.own", "own\n");
    let (code, said) = world.heimr("Air", &["--machine", "Mini", "commit"]);
    assert_eq!(code, 0, "{said}");
    let left = "left out of the commit: dots/air/.bbb; the rule";
    assert!(words(&said).contains(left), "{said}");
    put(".gitignore", "");
    assert!(has("dots/air/.bbb"));
    assert!(has("dots/machines/Air/.own"));
    gone("dots/air");
    assert!(!has("dots/air/.bbb"));
    gone("dots/machines/Air");
    put("heimr.toml", &mini);
    assert!(!has("dots/machines/Air/.own"));
}

#[test]
fn files_remove_asks_for_what_git_would_not_give_back() {
    let world = World::new("gives-back", &trio(), &["Desk"]);
    let home = format!("{REPO}/files/home");
    let put = |name: &str, text: &str| world.put(&format!("{home}/{name}"), text);
    let link = |name: &str, to: &str| {
        let at = world.at(&format!("{home}/{name}"));
        let _ = std::fs::remove_file(&at);
        std::os::unix::fs::symlink(to, at).unwrap();
    };
    let remove = |name: &str| {
        let path = format!("~/{name}");
        let args = ["files", "remove", &path, "--to", "shared"];
        let (code, said) = world.heimr("Desk", &args);
        (code, words(&said))
    };
    let attributes = "*.png text\n.conf filter=nopw\n.lost filter=nopw\n.gone filter=missing\n";
    world.put(&format!("{REPO}/.gitattributes"), attributes);
    world.git(REPO, &["config", "filter.nopw.clean", "sed /password/d"]);
    put(".conf", "user=a\npassword=only-here\n");
    put(".lost", "user=b\n");
    put(".gone", "a\n");
    put(".crlf", "a\r\nb\r\n");
    put(".lf", "a\nb\n");
    put(".x.png", "\u{1}PNG\r\n\0\n");
    link(".link", "one");
    world.git(REPO, &["add", ".gitattributes", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "all"]);
    let (code, said) = remove(".conf");
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains(".conf is neither in the last commit"),
        "{said}"
    );
    world.git(REPO, &["config", "core.autocrlf", "input"]);
    put(".lf", "a\r\nb\r\n");
    put(".new", "new\n");
    std::os::unix::fs::symlink("nowhere", world.at(&format!("{home}/.dang"))).unwrap();
    assert_eq!(remove(".new").0, 2);
    assert_eq!(remove(".dang").0, 2);
    assert_eq!(remove(".x.png").0, 2);
    let hidden = "files/home/.link";
    world.git(REPO, &["update-index", "--assume-unchanged", hidden]);
    link(".link", "two");
    assert_eq!(remove(".link").0, 2);
    for name in [".crlf", ".lf", ".lost", ".gone"] {
        let (code, said) = remove(name);
        assert_eq!(code, 0, "{name}: {said}");
        assert!(!said.contains("Trash"), "{name}: {said}");
    }
}

#[test]
fn one_file_git_cannot_read_leaves_the_others_alone() {
    let world = World::new("unreadable", &trio(), &["Desk"]);
    for name in ["a", "b", "c"] {
        world.put(&format!("{REPO}/files/home/.d/{name}"), name);
    }
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "three"]);
    let closed = world.at(&format!("{REPO}/files/home/.d/b"));
    let none = std::fs::Permissions::from_mode(0o000);
    std::fs::set_permissions(closed, none).unwrap();
    let (code, said) = world.heimr("Desk", &["files", "remove", "~/.d"]);
    let said = words(&said);
    assert_eq!(code, 2, "{said}");
    let why = "files/home/.d/b is not the same on this Mac and is moved to the Trash; Git does not report";
    assert!(said.contains(why), "{said}");
}

#[test]
fn a_folder_of_another_mac_never_stops_a_commit() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    for (name, says) in [
        (
            "ignored",
            "left out of the commit: dots/air/.p; the rule dots/",
        ),
        (
            "unborn",
            "left out of the commit: dots/air/.vim/; a folder with a .git",
        ),
        ("linked", "left out of the commit: dots/air; git add failed"),
        (
            "linked-repository",
            "left out of the commit: dots/air; git add failed",
        ),
    ] {
        let world = World::new(&format!("others-{name}"), &config, &["Desk"]);
        match name {
            "ignored" => {
                world.put(&format!("{REPO}/dots/air/.p"), "p\n");
                world.put(&format!("{REPO}/.git/info/exclude"), "dots/\n");
            }
            "unborn" => {
                world.git("", &["init", "--quiet", &format!("{REPO}/dots/air/.vim")]);
                world.put(&format!("{REPO}/dots/air/.vim/vimrc"), "v\n");
            }
            _ => {
                world.put(&format!("{REPO}/else/air/.p"), "p\n");
                std::os::unix::fs::symlink("else", world.at(&format!("{REPO}/dots"))).unwrap();
            }
        }
        if name == "linked-repository" {
            world.git("", &["init", "--quiet", &format!("{REPO}/else")]);
        }
        world.put(&format!("{REPO}/files/home/.b"), "b\n");
        let said = world.works("Desk", &["commit"]);
        assert!(said.contains(says), "{name}: {said}");
        let listed = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(listed.contains("files/home/.b"), "{name}: {listed}");
        assert!(!listed.contains("air"), "{name}: {listed}");
    }
}

#[test]
fn a_second_remote_does_not_hide_a_waiting_removal() {
    let world = World::new("second-remote", &trio(), &["Desk"]);
    let gone = trio().replace("[machine.Desk]", "[machine.Table]");
    assert_ne!(gone, trio());
    world.put(&format!("{REPO}/heimr.toml"), &gone);
    world.works("Desk", &["--machine", "Desk", "commit"]);
    world.git("", &["init", "--quiet", "--bare", "backup.git"]);
    let backup = world.at("backup.git");
    world.git(REPO, &["remote", "add", "backup", &backup]);
    world.git(REPO, &["push", "--quiet", "backup", "main"]);
    let said = world.works("Desk", &["--machine", "Desk", "commit", "--push"]);
    assert!(said.contains("Pushed 1 commit to origin/main"), "{said}");
}

#[test]
fn a_new_folder_deep_in_the_repository_is_committed() {
    let config = format!("[files]\ndir = \"config/dotfiles/home\"\n\n[machine.Desk]\n\n{MANAGE}");
    for finder in [false, true] {
        let world = World::new(&format!("deep-{finder}"), &config, &["Desk"]);
        let at = format!("{REPO}/config/dotfiles/home");
        world.git(REPO, &["rm", "-r", "--quiet", "files"]);
        world.git(REPO, &["commit", "--quiet", "-m", "no files"]);
        world.put(&format!("{at}/.zshrc"), "z\n");
        if finder {
            world.put(&format!("{at}/.DS_Store"), "x");
            world.put(&format!("{at}/.vim/.DS_Store"), "x");
        }
        world.works("Desk", &["commit"]);
        let listed = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD"]);
        assert!(listed.contains("config/dotfiles/home/.zshrc"), "{listed}");
        assert!(!listed.contains("DS_Store"), "{listed}");
    }
}

fn staged(world: &World) -> String {
    world.git(REPO, &["diff", "--cached", "--name-status"])
}

fn in_head(world: &World) -> String {
    world.git(REPO, &["ls-tree", "-r", "HEAD"])
}

fn unborn(world: &World, at: &str) {
    world.git("", &["init", "--quiet", &format!("{REPO}/{at}")]);
    world.put(&format!("{REPO}/{at}/vimrc"), "v\n");
}

#[test]
fn a_deleted_folder_is_committed_next_to_finder_and_temporary_files() {
    let config = format!("[machine.Air]\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("gone-finder", &config, &["Desk"]);
    let put = |name: &str| world.put(&format!("{REPO}/files/{name}"), "x\n");
    let gone = |name: &str| std::fs::remove_file(world.at(&format!("{REPO}/files/{name}")));
    let old = "home/..a.heimr-123-1";
    ["home/.a", old, "machines/Air/.x"]
        .iter()
        .for_each(|f| put(f));
    world.git(REPO, &["add", "files"]);
    world.git(REPO, &["commit", "--quiet", "-m", "all"]);
    let live = format!("home/..b.heimr-{}-1", std::process::id());
    [".DS_Store", "home/.DS_Store", &live]
        .iter()
        .for_each(|f| put(f));
    gone(old).unwrap();
    std::fs::remove_dir_all(world.at(&format!("{REPO}/files/machines"))).unwrap();
    world.works("Desk", &["commit"]);
    let head = in_head(&world);
    assert!(head.contains("files/home/.a"), "{head}");
    for name in ["machines", "heimr-", "DS_Store"] {
        assert!(!head.contains(name), "{name}: {head}");
    }
    assert_eq!(staged(&world), "");
}

#[test]
fn a_commit_that_fails_leaves_nothing_staged() {
    let config = format!("[files]\ndir = \"dots/home\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("fails-clean", &config, &["Desk"]);
    world.put(&format!("{REPO}/dots/home/.a"), "a\n");
    world.put(&format!("{REPO}/dots/home/.DS_Store"), "x");
    unborn(&world, "dots/machines/Desk/.vim");
    let (code, said) = world.heimr("Desk", &["commit"]);
    assert_eq!(code, 1, "{said}");
    assert_eq!(staged(&world), "");
}

#[test]
fn a_folder_left_out_stays_as_the_last_commit_has_it() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("left-as-is", &config, &["Desk"]);
    let vim = format!("{REPO}/dots/air/.vim");
    unborn(&world, "dots/air/.vim");
    world.git(&vim, &["add", "vimrc"]);
    world.git(&vim, &["commit", "--quiet", "-m", "vim"]);
    world.git(REPO, &["add", "dots"]);
    world.git(REPO, &["commit", "--quiet", "-m", "vim"]);
    let before = in_head(&world);
    assert!(before.contains("160000"), "{before}");
    world.put(&format!("{vim}/more"), "m\n");
    world.git(&vim, &["add", "more"]);
    world.git(&vim, &["commit", "--quiet", "-m", "more"]);
    world.put(&format!("{REPO}/dots/air/.new"), "n\n");
    let said = world.works("Desk", &["commit"]);
    assert!(
        said.contains("left out of the commit: dots/air/.vim"),
        "{said}"
    );
    let head = in_head(&world);
    let link = before.lines().find(|l| l.starts_with("160000")).unwrap();
    assert!(head.contains(link), "{head}");
    assert!(head.contains("dots/air/.new"), "{head}");
    assert_eq!(staged(&world), "");
}

#[test]
fn a_folder_of_another_mac_below_files_does_not_stop_a_commit() {
    let config = format!("[machine.Air]\nfiles.dir = \"files/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("below-files", &config, &["Desk"]);
    unborn(&world, "files/air/.vim");
    world.put(&format!("{REPO}/files/air/.c"), "c\n");
    world.put(&format!("{REPO}/files/home/.b"), "b\n");
    let said = world.works("Desk", &["commit"]);
    assert!(
        said.contains("left out of the commit: files/air/.vim/"),
        "{said}"
    );
    let head = in_head(&world);
    assert!(head.contains("files/home/.b"), "{head}");
    world.put(&format!("{REPO}/.git/info/exclude"), "files/air\n");
    world.put(&format!("{REPO}/files/home/.c"), "c\n");
    let said = world.works("Desk", &["commit"]);
    assert!(said.contains("the rule files/air"), "{said}");
    assert!(in_head(&world).contains("files/home/.c"), "{said}");
    assert_eq!(staged(&world), "");
}

fn exclude(world: &World, rules: &str) {
    world.put(&format!("{REPO}/.git/info/exclude"), rules);
}

#[test]
fn a_folder_above_the_own_one_is_checked_like_it() {
    let config = format!("[files]\ndir = \"dots/home\"\n\n[machine.Air]\nfiles.dir = \"dots\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("above", &config, &["Desk"]);
    let put = |name: &str, text: &str| world.put(&format!("{REPO}/dots/{name}"), text);
    put("home/.a", "a\n");
    put(".hid", "h\n");
    put(".gitignore", ".hid\n");
    world.works("Desk", &["commit"]);
    assert!(in_head(&world).contains("dots/.hid"));
    exclude(&world, "*.key\n");
    put("x.key", "k\n");
    let (code, said) = world.heimr("Desk", &["commit"]);
    assert_eq!(code, 1, "{said}");
    assert!(
        words(&said).contains("dots/x.key; the rule *.key"),
        "{said}"
    );
}

#[test]
fn what_git_takes_of_a_failing_folder_is_committed() {
    let config = format!("[machine.Air]\nfiles.dir = \"files/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("rest", &config, &["Desk"]);
    let put = |name: &str, text: &str| world.put(&format!("{REPO}/files/{name}"), text);
    let content = |name: &str| world.git(REPO, &["show", &format!("HEAD:files/{name}")]);
    ["air/.p", "air/.q", "home/.local"]
        .iter()
        .for_each(|f| put(f, "one\n"));
    world.works("Desk", &["commit"]);
    let local = "files/home/.local";
    world.git(REPO, &["update-index", "--assume-unchanged", local]);
    put("home/.local", "private\n");
    put("air/.p", "two\n");
    put("air/.r", "new\n");
    std::fs::remove_file(world.at(&format!("{REPO}/files/air/.q"))).unwrap();
    unborn(&world, "files/air/.vim");
    let said = world.works("Desk", &["commit"]);
    assert!(
        said.contains("left out of the commit: files/air/.vim/; a folder"),
        "{said}"
    );
    let head = in_head(&world);
    assert!(
        head.contains("files/air/.r") && !head.contains("files/air/.q"),
        "{head}"
    );
    assert_eq!(content("air/.p"), "two");
    exclude(&world, "files/air/\n");
    put("air/.p", "three\n");
    put("home/.a", "a\n");
    let said = world.works("Desk", &["commit"]);
    assert!(said.contains("the rule files/air/"), "{said}");
    assert_eq!(content("air/.p"), "three");
    assert_eq!(content("home/.a"), "a");
    assert_eq!(content("home/.local"), "one");
}

#[test]
fn a_refused_commit_keeps_the_marks_in_the_index() {
    let config = format!("[machine.Desk]\n\n{MANAGE}");
    let world = World::new("marks", &config, &["Desk"]);
    let put = |name: &str, text: &str| world.put(&format!("{REPO}/files/home/{name}"), text);
    put(".local", "one\n");
    world.works("Desk", &["commit"]);
    let local = "files/home/.local";
    world.git(REPO, &["update-index", "--assume-unchanged", local]);
    put(".local", "private\n");
    exclude(&world, "*.key\n");
    put("x.key", "k\n");
    put(".a", "a\n");
    let (code, said) = world.heimr("Desk", &["commit"]);
    assert_eq!(code, 1, "{said}");
    assert_eq!(staged(&world), "");
    let marked = world.git(REPO, &["ls-files", "-v", local]);
    assert!(marked.starts_with("h "), "{marked}");
}

#[test]
fn changes_in_an_ignored_folder_of_another_mac_are_committed() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("ignored-changes", &config, &["Desk"]);
    let at = format!("{REPO}/dots/air/.p");
    world.put(&at, "one\n");
    world.works("Desk", &["commit"]);
    exclude(&world, "dots/air/\n");
    world.put(&at, "two\n");
    let said = world.works("Desk", &["commit"]);
    assert!(!said.contains("out of the commit"), "{said}");
    assert_eq!(world.git(REPO, &["show", "HEAD:dots/air/.p"]), "two");
}

#[test]
fn a_folder_between_two_others_is_committed() {
    let config = format!("[files]\ndir = \"dots/home\"\n\n[machine.Air]\nfiles.dir = \"dots\"\n\n[machine.Mini]\nfiles.dir = \"dots/mini\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("between", &config, &["Desk"]);
    world.put(&format!("{REPO}/dots/home/.a"), "a\n");
    world.put(&format!("{REPO}/dots/mini/.m"), "m\n");
    world.works("Desk", &["commit"]);
    assert!(in_head(&world).contains("dots/mini/.m"));
}

#[test]
fn a_staged_repository_of_another_mac_does_not_reach_the_commit() {
    for at in ["dots/air", "files/air"] {
        let config = format!("[machine.Air]\nfiles.dir = \"{at}\"\n\n[machine.Desk]\n\n{MANAGE}");
        let world = World::new(&format!("link-{}", &at[..4]), &config, &["Desk"]);
        let vim = format!("{REPO}/{at}/.vim");
        let more = |name: &str| {
            world.put(&format!("{vim}/{name}"), "v\n");
            world.git(&vim, &["add", name]);
            world.git(&vim, &["commit", "--quiet", "-m", name]);
        };
        unborn(&world, &format!("{at}/.vim"));
        more("one");
        world.git(REPO, &["add", at]);
        world.put(&format!("{REPO}/files/home/.a"), "a\n");
        let said = world.works("Desk", &["commit"]);
        assert!(
            said.contains(&format!("left out of the commit: {at}/.vim")),
            "{said}"
        );
        let head = in_head(&world);
        assert!(!head.contains("160000") && head.contains(".a"), "{head}");
        world.git(REPO, &["add", at]);
        world.git(REPO, &["commit", "--quiet", "-m", "link"]);
        let before = in_head(&world);
        assert!(before.contains("160000"), "{before}");
        exclude(&world, &format!("{at}/\n"));
        more("two");
        world.works("Desk", &["commit"]);
        assert_eq!(in_head(&world), before);
    }
}

#[test]
fn a_file_git_cannot_add_is_named_and_the_others_are_committed() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    let world = World::new("cannot-add", &config, &["Desk"]);
    let put = |name: &str| world.put(&format!("{REPO}/dots/air/{name}"), name);
    [".x.bin", ".b"].iter().for_each(|f| put(f));
    world.works("Desk", &["commit"]);
    world.put(
        &format!("{REPO}/.git/info/attributes"),
        "*.bin filter=gone\n",
    );
    world.git(REPO, &["config", "filter.gone.clean", "/usr/bin/false"]);
    world.git(REPO, &["config", "filter.gone.required", "true"]);
    let change = |name: &str| world.put(&format!("{REPO}/dots/air/{name}"), "changed\n");
    [".x.bin", ".b", ".new", ".y.bin"]
        .iter()
        .for_each(|f| change(f));
    let said = world.works("Desk", &["commit"]);
    assert!(
        said.contains("left out of the commit: dots/air/.x.bin, dots/air/.y.bin; git add failed"),
        "{said}"
    );
    let of = |name: &str| world.git(REPO, &["show", &format!("HEAD:dots/air/{name}")]);
    assert_eq!(
        [of(".x.bin"), of(".b"), of(".new")],
        [".x.bin", "changed", "changed"]
    );
    std::fs::remove_file(world.at(&format!("{REPO}/dots/air/.x.bin"))).unwrap();
    world.put(&format!("{REPO}/dots/air/.good"), "good\n");
    world.put(&format!("{REPO}/dots/air/.b"), "again\n");
    let said = world.works("Desk", &["commit"]);
    let why = "left out of the commit: dots/air/.y.bin; git add failed";
    assert!(said.contains(why), "{said}");
    assert_eq!([of(".b"), of(".good")], ["again", "good"]);
}

#[test]
fn a_merge_keeps_what_the_other_side_did_with_a_repository() {
    let config = format!("[machine.Air]\nfiles.dir = \"dots/air\"\n\n[machine.Desk]\n\n{MANAGE}");
    for moved in [true, false] {
        let world = World::new(&format!("merge-link-{moved}"), &config, &["Desk"]);
        let git = |args: &[&str]| world.git(REPO, args);
        let vim = format!("{REPO}/dots/air/.vim");
        unborn(&world, "dots/air/.vim");
        let more = |name: &str| {
            world.put(&format!("{vim}/{name}"), "v\n");
            world.git(&vim, &["add", name]);
            world.git(&vim, &["commit", "--quiet", "-m", name]);
        };
        more("one");
        git(&["add", "dots"]);
        git(&["commit", "--quiet", "-m", "link"]);
        git(&["checkout", "--quiet", "-b", "other"]);
        if moved {
            more("two");
            git(&["add", "dots"]);
        } else {
            git(&["rm", "--quiet", "--cached", "dots/air/.vim"]);
        }
        git(&["commit", "--quiet", "-m", "other side"]);
        let theirs = in_head(&world);
        git(&["checkout", "--quiet", "main"]);
        world.put(&format!("{REPO}/note"), "n\n");
        git(&["add", "note"]);
        git(&["commit", "--quiet", "-m", "note"]);
        git(&["merge", "--quiet", "--no-commit", "other"]);
        world.works("Desk", &["commit"]);
        let link = |head: &str| {
            head.lines()
                .find(|l| l.starts_with("160000"))
                .map(String::from)
        };
        assert_eq!(link(&in_head(&world)), link(&theirs), "{moved}");
        assert_eq!(link(&theirs).is_some(), moved);
        if moved {
            git(&["rm", "--quiet", "--cached", "dots/air/.vim"]);
            world.works("Desk", &["commit"]);
            assert_eq!(link(&in_head(&world)), None);
        }
    }
}

fn uncontrolled(name: &str) -> World {
    let config = format!("[machine.Boss]\n\n[machine.Desk]\nssh = \"me@desk\"\n\n{MANAGE}");
    let world = World::new(name, &config, &["Boss", "Desk"]);
    world.works("Desk", &["apply", "--all", "--yes"]);
    world.works("Desk", &["agent", "install"]);
    world
}

fn named_in(world: &World, mac: &str) -> String {
    let words = world.agent(mac);
    let at = words.iter().position(|w| w == "--machine").unwrap();
    words[at + 1].clone()
}

#[test]
fn a_mac_follows_its_rename_although_another_one_has_the_old_name() {
    let world = uncontrolled("taken-again");
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    assert!(
        said.contains("the Mac that is Old now was called Desk before"),
        "{said}"
    );
    let own = "Boss/.config/heimr/repo/files/machines/Desk/.own";
    world.put(own, "for the new one\n");
    world.works("Boss", &["commit", "--push"]);
    sync_is_held(&world, "Desk");
    let (code, said) = world.heimr("Desk", &FOLLOW[..4]);
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("heimr machine rename Desk Old --follow"),
        "{said}"
    );
    let said = world.works("Desk", &FOLLOW);
    assert!(
        said.contains("[machine.Desk] remains, it is for another Mac now"),
        "{said}"
    );
    assert!(said.contains("export HEIMR_MACHINE=Old"), "{said}");
    assert_eq!(named_in(&world, "Desk"), "Old");
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let said = world.works("Desk", &["--machine", "Old", "status"]);
    assert!(said.contains("Everything in sync on Old"), "{said}");
    let said = world.works("Desk", &FOLLOW);
    assert!(said.contains("export HEIMR_MACHINE=Old"), "{said}");
}

#[test]
fn a_mac_does_not_become_another_one_that_was_there_all_along() {
    let world = uncontrolled("no-other");
    world.works("Boss", &["machine", "add", "Mini", "--ssh", "me@mini"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let (code, said) = world.heimr("Desk", &["machine", "rename", "Desk", "Mini", "--yes"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("[machine.Mini] is already in"), "{said}");
    let words = world.agent("Desk");
    assert!(!words.contains(&"Mini".to_string()), "{words:?}");
}

#[test]
fn two_renames_in_a_row_name_the_command_that_works_there() {
    let world = uncontrolled("in-a-row");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    assert!(said.contains("On Desk, once the new name"), "{said}");
    assert!(said.contains("heimr machine rename Desk Atelier"), "{said}");
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let (code, said) = world.heimr("Desk", &["machine", "rename", "Atlier", "Atelier"]);
    assert_eq!(code, 1, "{said}");
    assert!(
        words(&said).contains("heimr machine rename Desk Atelier"),
        "{said}"
    );
    world.works("Desk", &["machine", "rename", "Desk", "Atelier", "--yes"]);
    assert_eq!(named_in(&world, "Desk"), "Atelier");
}

#[test]
fn two_renames_of_a_trusted_mac_name_the_command_that_works_there() {
    let world = two_controlled("trusted-row");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    assert!(said.contains("heimr machine rename Desk Atelier"), "{said}");
    assert!(said.contains("heimr fleet remove Desk deletes"), "{said}");
}

fn plain_macs(name: &str, sections: &str, macs: &[&str]) -> World {
    let world = World::new(name, &format!("{sections}\n{MANAGE}"), macs);
    for mac in macs {
        world.works(mac, &["apply", "--all", "--yes"]);
    }
    world
}

fn sync_is_held(world: &World, mac: &str) -> String {
    let (code, said) = world.heimr(mac, &["sync"]);
    assert_eq!(code, 1, "{said}");
    let way = format!("machine rename {mac} ");
    assert!(words(&said).contains(&way), "{said}");
    assert!(said.contains("--keep"), "{said}");
    said
}

fn follows_as_old(world: &World) {
    let own = "Boss/.config/heimr/repo/files/machines/Desk/.own";
    world.put(own, "for the new one\n");
    world.works("Boss", &["commit", "--push"]);
    sync_is_held(world, "Desk");
    let rename = ["machine", "rename", "Desk", "Old", "--yes"];
    let (code, said) = world.heimr("Desk", &rename);
    assert_eq!(code, 2, "{said}");
    let said = words(&said);
    let way = "`heimr machine rename Desk Old --follow` moves what heimr keeps here to Old";
    assert!(said.contains(way), "{said}");
    let follow = [&rename[..], &["--follow"]].concat();
    let said = world.works("Desk", &follow);
    let stays = "[machine.Desk] remains, it is for another Mac now";
    assert!(said.contains(stays), "{said}");
    assert!(said.contains("Desk is called Old now"), "{said}");
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    world.put("Desk/name", "Old");
    let said = world.works("Desk", &["status"]);
    assert!(said.contains("Everything in sync on Old"), "{said}");
    world.works("Desk", &follow);
    world.heimr("Desk", &["apply", "--yes"]);
    assert_eq!(world.read("Desk/.own"), "own\n");
}

const EARLIER: &str = "the Mac that is Old now was called Desk before; unless that is done, run `heimr sync` and `heimr machine rename Desk Old --follow` there";

#[test]
fn a_mac_follows_its_rename_when_the_new_section_under_the_old_name_is_the_same() {
    let sections = "[profile.office]\n\n[machine.Boss]\nprofiles = [\"office\"]\n\n[machine.Desk]\nprofiles = [\"office\"]\n";
    let world = plain_macs("the-same", sections, &["Boss", "Desk"]);
    let said = world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    let told = "heimr sync heimr machine rename Desk Old --follow";
    assert!(said.contains(told), "{said}");
    let add = ["machine", "add", "Desk", "--profile", "office"];
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &add);
    assert!(said.contains(EARLIER), "{said}");
    let older = "but one that is older than 0.4.0 takes the new section of Desk for its own and has to be updated first";
    assert!(said.contains(older), "{said}");
    follows_as_old(&world);
}

#[test]
fn a_rename_from_long_ago_is_named_when_the_old_name_comes_back() {
    let sections = "[machine.Boss]\nssh = \"0\"\n\n[machine.Desk]\n\n[machine.Other]\n";
    let world = World::new(
        "long-ago",
        &format!("{sections}\n{MANAGE}"),
        &["Boss", "Desk", "Other"],
    );
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Boss", &["commit"]);
    let boss = "Boss/.config/heimr/repo";
    for n in 0..31 {
        let (from, to) = (format!("ssh = \"{n}\""), format!("ssh = \"{}\"", n + 1));
        edited(&world, "Boss", &from, &to);
        world.git(boss, &["commit", "--quiet", "-am", "more"]);
    }
    world.git(boss, &["push", "--quiet"]);
    let other = "Other/.config/heimr/repo";
    world.git(other, &["pull", "--quiet"]);
    let add = ["machine", "add", "Desk"];
    let said = world.works("Other", &add);
    assert!(said.contains(EARLIER), "{said}");

    std::fs::remove_dir_all(world.at(other)).unwrap();
    let origin = format!("file://{}", world.at("origin.git"));
    world.git("", &["clone", "--quiet", "--depth", "1", &origin, other]);
    let said = world.works("Other", &add);
    assert!(said.contains(EARLIER), "{said}");
}

#[test]
fn every_mac_that_had_a_name_before_is_named_when_it_comes_back() {
    let sections = "[machine.Boss]\n\n[machine.Desk]\nssh = \"me@desk\"\n";
    let world = plain_macs("had-before", sections, &["Boss", "Desk"]);
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "rename", "Desk", "Newer", "--yes"]);
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@third"]);
    assert!(said.contains(EARLIER), "{said}");
    let newer = EARLIER.replace("Old", "Newer");
    assert!(said.contains(&newer), "{said}");
    world.works("Boss", &["commit"]);

    world.works("Boss", &["machine", "rename", "Boss", "Chief", "--yes"]);
    world.works("Boss", &["machine", "rename", "Chief", "Boss", "--yes"]);
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["machine", "add", "Chief"]);
    assert!(!said.contains("was called"), "{said}");
    world.works("Boss", &["machine", "rename", "Newer", "Mini", "--yes"]);
    world.works("Boss", &["machine", "rename", "Mini", "Newer", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "remove", "Newer", "--yes"]);
    let said = world.works("Boss", &["machine", "add", "Newer"]);
    assert!(!said.contains("was called"), "{said}");
}

#[test]
fn a_mac_follows_its_rename_when_its_section_was_changed_before_the_commit() {
    let sections = "[machine.Boss]\n\n[machine.Desk]\nssh = \"me@desk\"\n";
    let world = plain_macs("changed", sections, &["Boss", "Desk"]);
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    edited(&world, "Boss", "me@desk", "me@old");
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    assert!(said.contains(EARLIER), "{said}");
    follows_as_old(&world);
}

#[test]
fn two_macs_follow_when_one_took_the_name_of_the_other() {
    let sections = "[machine.Boss]\n\n[machine.Desk]\n\n[machine.Mini]\n";
    let world = plain_macs("swapped", sections, &["Boss", "Desk", "Mini"]);
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["machine", "rename", "Mini", "Desk", "--yes"]);
    assert!(said.contains(EARLIER), "{said}");
    follows_as_old(&world);
    world.works("Mini", &["sync"]);
    let follow = ["machine", "rename", "Mini", "Desk", "--follow", "--yes"];
    let said = world.works("Mini", &follow);
    assert!(said.contains("Mini is called Desk now"), "{said}");
}

#[test]
fn only_the_renamed_mac_follows_and_only_once_the_name_is_there() {
    let world = uncontrolled("only-it");
    let follow = ["machine", "rename", "Desk", "Old", "--follow", "--yes"];
    let before = world.config("Desk");
    let (code, said) = world.heimr("Desk", &follow);
    assert_eq!(code, 1, "{said}");
    let said = words(&said);
    assert!(said.contains("no [machine.Old] yet"), "{said}");
    assert!(said.contains("heimr sync"), "{said}");
    assert_eq!(world.config("Desk"), before);
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    let (code, said) = world.heimr("Boss", &follow);
    assert_eq!(code, 1, "{said}");
    let said = words(&said);
    assert!(said.contains("heimr knows this one as Boss"), "{said}");
}

#[test]
fn a_mac_that_remembers_nothing_is_told_which_name_it_still_has() {
    let world = World::new("nothing", &trio(), &["Boss", "Desk"]);
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let rename = ["machine", "rename", "Atlier", "Atelier", "--yes"];
    let (code, said) = world.heimr("Desk", &rename);
    assert_eq!(code, 1, "{said}");
    let way = "heimr machine rename Desk Atelier --follow";
    assert!(words(&said).contains(way), "{said}");
    let follow = ["machine", "rename", "Desk", "Atelier", "--follow", "--yes"];
    let said = world.works("Desk", &follow);
    assert!(said.contains("export HEIMR_MACHINE=Atelier"), "{said}");
}

#[test]
fn a_mac_without_a_section_is_not_told_to_take_another_ones() {
    for ssh in ["me@desk", "me@boss"] {
        let sections = format!(
            "[machine.Boss]\nssh = \"me@boss\"\n\n[machine.Desk]\nssh = \"{ssh}\"\n\n[machine.Mini]\n"
        );
        let world = plain_macs("no-section", &sections, &["Boss"]);
        let config = world.config("Boss");
        let own = "[machine.Boss]\nssh = \"me@boss\"\n\n";
        let repo = "Boss/.config/heimr/repo/heimr.toml";
        world.put(repo, &config.replace(own, ""));
        let rename = ["machine", "rename", "Desk", "Atelier", "--yes"];
        world.works("Boss", &rename);
        let said = world.works("Boss", &rename);
        let nothing = "Nothing is left under the name Desk";
        assert!(said.contains(nothing), "{ssh}: {said}");
        assert!(!said.contains("rename Boss Atelier"), "{ssh}: {said}");
        let follow = ["machine", "rename", "Desk", "Atelier", "--follow", "--yes"];
        let (code, said) = world.heimr("Boss", &follow);
        assert_eq!(code, 1, "{ssh}: {said}");
        assert!(!said.contains("rename Boss Atelier"), "{ssh}: {said}");
    }
}

const ATELIER: &str = "heimr machine rename Desk Atelier --follow";

fn renamed_twice(world: &World) -> String {
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    words(&said)
}

#[test]
fn a_second_rename_after_the_push_names_a_command_for_either_name() {
    for again in [false, true] {
        let world = uncontrolled("either-name");
        let said = renamed_twice(&world);
        let told = "heimr machine rename Atlier Atelier --follow";
        assert!(said.contains(told), "{said}");
        let other =
            format!("If heimr there still uses the name Desk, the second one is this: {ATELIER}");
        assert!(said.contains(&other), "{said}");
        if again {
            world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
        }
        world.works("Boss", &["commit", "--push"]);
        if again {
            sync_is_held(&world, "Desk");
        } else {
            world.works("Desk", &["sync"]);
        }
        let wrong = [
            "machine", "rename", "Atlier", "Atelier", "--follow", "--yes",
        ];
        let (code, said) = world.heimr("Desk", &wrong);
        assert_eq!(code, 1, "{said}");
        let way = format!("`{ATELIER}` takes the name here");
        assert!(words(&said).contains(&way), "{said}");
        let follow = ["machine", "rename", "Desk", "Atelier", "--follow", "--yes"];
        world.works("Desk", &follow);
        assert_eq!(named_in(&world, "Desk"), "Atelier");
    }
}

#[test]
fn a_mac_that_followed_the_first_rename_is_told_to_go_on_from_there() {
    let world = uncontrolled("from-there");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let first = ["machine", "rename", "Desk", "Atlier", "--follow", "--yes"];
    world.works("Desk", &first);
    world.put("Desk/name", "Atlier");
    world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let follow = ["machine", "rename", "Desk", "Atelier", "--follow", "--yes"];
    let (code, said) = world.heimr("Desk", &follow);
    assert_eq!(code, 1, "{said}");
    let way = "`heimr machine rename Atlier Atelier --follow` takes the name here";
    assert!(words(&said).contains(way), "{said}");
}

#[test]
fn a_section_changed_between_two_renames_still_names_the_command_that_works() {
    let world = uncontrolled("between");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    edited(&world, "Boss", "me@desk", "me@atelier");
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Atelier", "--yes"]);
    assert!(
        words(&said).contains(&format!("heimr sync {ATELIER}")),
        "{said}"
    );
    assert!(!said.contains("Atlier Atelier --follow"), "{said}");
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let rename = ["machine", "rename", "Atlier", "Atelier", "--yes"];
    let (code, said) = world.heimr("Desk", &rename);
    assert_eq!(code, 1, "{said}");
    let said = words(&said);
    assert!(said.contains("still uses the name Desk"), "{said}");
    let open = "heimr machine rename Desk <new name> --follow";
    assert!(said.contains(open), "{said}");
    let (code, said) = world.heimr("Desk", &[&rename[..], &["--follow"]].concat());
    assert_eq!(code, 1, "{said}");
    let way = format!("if Desk was renamed to Atelier, `{ATELIER}` takes the name here");
    assert!(words(&said).contains(&way), "{said}");
    let follow = ["machine", "rename", "Desk", "Atelier", "--follow", "--yes"];
    world.works("Desk", &follow);
    let said = world.works("Desk", &rename);
    assert!(!said.contains("<new name> --follow"), "{said}");
}

#[test]
fn a_rename_that_went_on_from_a_third_mac_is_still_warned_about() {
    let warned = format!(
        "the Mac that is Atelier now was called Desk before; unless that is done, run `heimr sync` and `{ATELIER}` there"
    );
    for changed in [false, true] {
        let world = World::new("went-on", &trio(), &["Boss", "Desk", "Mini"]);
        world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
        if changed {
            edited(&world, "Boss", "me@desk", "me@atelier");
        }
        world.works("Boss", &["commit", "--push"]);
        world.works("Mini", &["sync"]);
        let second = ["machine", "rename", "Atlier", "Atelier", "--yes"];
        world.works("Mini", &second);
        world.works("Mini", &["commit", "--push"]);
        world.works("Boss", &["sync"]);
        let said = world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
        assert!(words(&said).contains(&warned), "{changed}: {said}");
    }
}

#[test]
fn a_rename_taken_back_asks_nothing_of_the_other_mac() {
    let world = uncontrolled("back");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Desk", "--yes"]);
    assert!(said.contains("Atlier is called Desk now"), "{said}");
    assert!(!said.contains("run these two"), "{said}");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Desk", "--yes"]);
    let told = "heimr machine rename Atlier Desk --follow";
    assert!(said.contains(told), "{said}");
}

#[test]
fn a_rename_taken_back_after_the_push_tells_a_trusted_mac_its_way_back() {
    let world = two_controlled("trusted-back");
    world.works("Boss", &["machine", "rename", "Desk", "Atlier", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "rename", "Atlier", "Desk", "--yes"]);
    let told = "heimr machine rename Atlier Desk --follow";
    assert!(said.contains(told), "{said}");
}

#[test]
fn a_mac_that_follows_its_rename_leaves_the_report_of_the_next_one_alone() {
    let world = World::new("their-report", &trio(), &["Boss", "Desk", "Mini"]);
    world.controlled();
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk"]);
    world.works("Boss", &["commit", "--push"]);
    world.put("Mini/name", "Desk");
    world.heimr("Mini", &["sync"]);
    world.works("Mini", &KEEP);
    world.works("Mini", &["agent", "install"]);
    let public = world.at("control.pub");
    let allow = ["remote", "allow", "--mode", "settings", "--key", &public];
    let (code, said) = world.in_a_terminal("Mini", &allow, "y\n");
    assert_eq!(code, 0, "{said}");
    let tip = ["rev-parse", "heimr/reports/Desk"];
    let before = world.git("origin.git", &tip);
    world.agent_runs("Mini");
    let theirs = world.git("origin.git", &tip);
    assert_ne!(theirs, before);
    sync_is_held(&world, "Desk");
    world.works("Desk", &FOLLOW);
    assert_eq!(world.git("origin.git", &tip), theirs);
    world.agent_runs("Desk");
    assert_eq!(world.git("origin.git", &tip), theirs);
    assert!(world.branches().contains("heimr/reports/Old"));
}

#[test]
fn a_folder_with_nothing_but_finder_notes_does_not_stop_a_rename() {
    let world = World::new("finder", &trio(), &["Desk"]);
    let moved = format!("{REPO}/files/machines/Studio");
    for folder in ["", ".config/", ".config/app/"] {
        world.put(&format!("{moved}/{folder}.DS_Store"), "x");
    }
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(!world.dir.join(&moved).join(".config").exists());
    assert_eq!(world.read(&format!("{moved}/.own")), "own\n");
    assert!(!world.dir.join(REPO).join("files/machines/Desk").exists());
}

#[test]
fn a_repository_named_from_the_current_folder_is_looked_for_at_its_full_path() {
    let world = World::new("dot", &trio(), &["Boss"]);
    let log = world.at("ssh.log");
    let script = format!("#!/bin/bash\necho \"$*\" >> '{log}'\nexit 255\n");
    world.put("bin/ssh", &script);
    let here = world.dir.join("Boss/.config/heimr/repo");
    for repo in [".", "../repo"] {
        let out = world
            .command("Boss", env!("CARGO_BIN_EXE_heimr"))
            .args(["--repo", repo, "fleet", "status", "--ssh", "Desk"])
            .current_dir(&here)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let asked = world.read("ssh.log");
        assert!(
            asked.contains(".config/heimr/repo; [ -e"),
            "{asked}{}",
            text(&out)
        );
        assert!(!asked.contains("repo=."), "{asked}");
        assert!(!asked.contains(".."), "{asked}");
        std::fs::remove_file(&log).unwrap();
    }
}

fn renamed_by_hand(world: &World, mac: &str, args: &[&str]) {
    world.works(mac, args);
    let notes = format!("{mac}/.config/heimr/repo/.heimr");
    std::fs::remove_dir_all(world.dir.join(notes)).unwrap();
}

fn give_desk_away_once(world: &World) {
    if !world.config("Boss").contains("me@new") {
        return give_desk_away(world);
    }
    world.heimr("Boss", &["commit", "--push"]);
}

const DEFAULTS: &str = r#"#!/bin/sh
at="$HOME/store.plist"
buddy=/usr/libexec/PlistBuddy
case "$1" in
export) cat "$at" ;;
write)
  $buddy -c "Delete :$3" "$at" >/dev/null 2>&1
  $buddy -c "Add :$3 integer $5" "$at" >/dev/null ;;
*) exit 1 ;;
esac
"#;

const EMPTY: &str = "<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>\n";

const ALLOW: [&str; 6] = [
    "agent",
    "install",
    "--allow",
    "defaults",
    "--domains",
    "dev.t",
];

fn section(mac: &str, k: u8) -> String {
    format!("[machine.{mac}]\nssh = \"me@{mac}\"\ndefaults.\"dev.t\".k = {k}\n\n")
}

fn three(name: &str) -> World {
    let world = three_with(name, &[section("Desk", 1), section("Mini", 2)].concat());
    for (mac, k) in [("Desk", "1"), ("Mini", "2")] {
        assert_eq!(value(&world, mac), k);
    }
    world
}

fn three_with(name: &str, sections: &str) -> World {
    let config = format!(
        "[machine.Boss]\n\n{sections}[automation]\nauto_apply = [\"defaults\"]\n\n{}",
        MANAGE.replace("defaults = false\n", "")
    );
    let world = World::new(name, &config, &["Boss", "Desk", "Mini"]);
    for (tool, script) in [("defaults", DEFAULTS), ("killall", "#!/bin/sh\nexit 1\n")] {
        world.put(&format!("bin/{tool}"), script);
        let path = world.dir.join("bin").join(tool);
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    for mac in ["Boss", "Desk", "Mini"] {
        world.put(&format!("{mac}/store.plist"), EMPTY);
    }
    for mac in ["Desk", "Mini"] {
        world.works(mac, &["apply", "--all", "--yes"]);
        world.works(mac, &ALLOW);
    }
    world
}

fn value(world: &World, mac: &str) -> String {
    let store = world.at(&format!("{mac}/store.plist"));
    let read = world
        .command(mac, "/usr/libexec/PlistBuddy")
        .args(["-c", "Print :k", &store])
        .output()
        .unwrap();
    text(&read).trim().to_string()
}

const FOLLOW: [&str; 6] = ["machine", "rename", "Desk", "Old", "--follow", "--yes"];

const KEEP: [&str; 5] = ["machine", "rename", "Desk", "Old", "--keep"];

const APPLY: [&str; 3] = ["apply", "--all", "--yes"];

fn renamed(world: &World, steps: &[(&str, &str)]) {
    for (old, new) in steps {
        world.works("Boss", &["machine", "rename", old, new, "--yes"]);
    }
}

fn give_desk_away(world: &World) {
    world.heimr("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    if world.config("Boss").contains("dev.t") {
        let new = "ssh = \"me@new\"\n";
        let set = format!("{new}defaults.\"dev.t\".k = 3\n");
        edited(world, "Boss", new, &set);
    }
    let own = "Boss/.config/heimr/repo/files/machines/Desk/.own";
    world.put(own, "for the new one\n");
    world.works("Boss", &["commit", "--push"]);
}

fn names_both(said: &str) {
    let said = words(said);
    for part in [
        "[machine.Desk] was renamed to [machine.Old], and there is a [machine.Desk] again",
        "machine rename Desk Old --follow",
        "machine rename Desk Old --keep",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

fn agent_waits(world: &World) {
    let (_, said) = world.agent_runs("Desk");
    names_both(&said);
    assert_eq!(value(world, "Desk"), "1", "{said}");
}

fn agent_goes_on(world: &World, mac: &str, k: &str) {
    let (code, said) = world.agent_runs(mac);
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("--keep"), "{said}");
    assert_eq!(value(world, mac), k, "{said}");
}

fn sync_waits(world: &World) {
    let said = sync_is_held(world, "Desk");
    names_both(&said);
}

fn refused(world: &World, args: &[&str]) {
    let (code, said) = world.heimr("Desk", args);
    assert_eq!(code, 1, "{args:?}: {said}");
    names_both(&said);
}

#[test]
fn the_agent_holds_back_once_another_mac_has_the_old_name() {
    for pushed_between in [true, false] {
        let world = three("agent-old");
        renamed(&world, &[("Desk", "Old")]);
        if pushed_between {
            world.works("Boss", &["commit", "--push"]);
            world.agent_runs("Desk");
            assert_eq!(value(&world, "Desk"), "1");
        }
        give_desk_away(&world);
        agent_waits(&world);
        sync_waits(&world);
        agent_waits(&world);
        world.works("Desk", &FOLLOW);
        agent_goes_on(&world, "Desk", "1");
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "1");
    }
}

#[test]
fn a_mac_that_took_the_rename_first_holds_back_when_the_name_is_given_away() {
    let world = three("agent-synced");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.heimr("Desk", &["sync"]);
    give_desk_away(&world);
    world.agent_runs("Desk");
    assert_eq!(value(&world, "Desk"), "1");
    sync_waits(&world);
    refused(&world, &APPLY);
}

#[test]
fn nothing_goes_by_the_old_name_until_the_mac_is_told_which_one_it_is() {
    let world = three("agent-taken");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_waits(&world);
    world.put("Desk/.newrc", "private\n");
    let before = world.config("Desk");
    for args in [
        &APPLY[..],
        &["plan"],
        &["status"],
        &["prune", "--yes"],
        &["files", "refresh"],
        &["files", "add", ".newrc", "--to", "here"],
        &["set", "dev.t", "k", "9", "--to", "here"],
        &["capture", "--to", "here", "--yes"],
        &["commit", "--push"],
    ] {
        refused(&world, args);
    }
    assert_eq!(value(&world, "Desk"), "1");
    assert_eq!(world.config("Desk"), before);
    world.works("Desk", &KEEP);
    agent_goes_on(&world, "Desk", "3");
    world.works("Desk", &APPLY);
}

#[test]
fn keeping_the_name_counts_when_an_apply_leaves_a_conflict() {
    let world = three("agent-conflict");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_waits(&world);
    let tool = world.at("bin/defaults");
    let write = ["write", "dev.t", "k", "-int", "7"];
    let done = world.command("Desk", &tool).args(write).output().unwrap();
    assert!(done.status.success(), "{done:?}");
    world.works("Desk", &KEEP);
    for _ in 0..2 {
        let (code, said) = world.heimr("Desk", &["apply"]);
        assert_eq!(code, 2, "{said}");
        assert!(!said.contains("--keep"), "{said}");
    }
    let (_, said) = world.agent_runs("Desk");
    assert!(!said.contains("--keep"), "{said}");
}

#[test]
fn a_section_removed_and_added_again_for_the_same_mac_is_no_rename() {
    for pushed_between in [true, false] {
        let world = three("agent-again");
        world.without_files_of("Boss", "Desk");
        world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
        if pushed_between {
            world.works("Boss", &["commit", "--push"]);
            world.agent_runs("Desk");
            assert_eq!(value(&world, "Desk"), "1");
        }
        give_desk_away(&world);
        agent_goes_on(&world, "Desk", "3");
        world.works("Desk", &APPLY);
    }
}

#[test]
fn a_mac_renamed_there_and_back_before_it_looked_is_asked_only_without_a_record() {
    for has_record in [true, false] {
        let world = three(&format!("agent-back-{has_record}"));
        renamed(&world, &[("Desk", "Old"), ("Old", "Desk")]);
        world.works("Boss", &["commit", "--push"]);
        if has_record {
            world.works("Desk", &["sync"]);
        } else {
            forgets_whose_state_it_is(&world, "Desk");
            let said = sync_is_held(&world, "Desk");
            let told = "[machine.Desk] was renamed to [machine.Old] and back";
            assert!(words(&said).contains(told), "{said}");
            world.works("Desk", &KEEP);
        }
        agent_goes_on(&world, "Desk", "1");
        world.works("Desk", &APPLY);
    }
}

#[test]
fn both_macs_hold_back_when_they_swap_their_names() {
    let world = three("agent-swap");
    renamed(
        &world,
        &[("Desk", "Old"), ("Mini", "Desk"), ("Old", "Mini")],
    );
    world.works("Boss", &["commit", "--push"]);
    for (mac, new) in [("Desk", "Mini"), ("Mini", "Desk")] {
        let before = value(&world, mac);
        let (_, said) = world.agent_runs(mac);
        let way = format!("machine rename {mac} {new} --follow");
        assert!(words(&said).contains(&way), "{said}");
        assert_eq!(value(&world, mac), before);
        world.heimr(mac, &["sync"]);
        world.works(mac, &["machine", "rename", mac, new, "--follow", "--yes"]);
        agent_goes_on(&world, mac, &before);
        world.put(&format!("{mac}/name"), new);
        world.works(mac, &APPLY);
        agent_goes_on(&world, mac, &before);
    }
}

#[test]
fn a_new_mac_with_an_old_name_is_asked_only_without_heimr_init() {
    for by_heimr in [true, false] {
        let world = three("agent-new");
        renamed(&world, &[("Desk", "Old")]);
        give_desk_away(&world);
        let origin = world.at("origin.git");
        world.put("New/name", "Desk");
        world.put("New/store.plist", EMPTY);
        if by_heimr {
            world.works("New", &["init", &origin]);
        } else {
            world.git("", &["clone", "--quiet", &origin, "New/.config/heimr/repo"]);
            names_both(&stopped(&world, "New", &APPLY));
            world.works("New", &KEEP);
        }
        world.works("New", &ALLOW);
        world.works("New", &APPLY);
        agent_goes_on(&world, "New", "3");
        edited(&world, "Boss", ".k = 3", ".k = 4");
        world.works("Boss", &["commit", "--push"]);
        agent_goes_on(&world, "New", "4");
        world.works("New", &APPLY);
        world.put("New/.new", "mine\n");
        world.works("New", &["files", "add", ".new", "--to", "here"]);
        world.works("New", &["commit", "--push"]);
        renamed(&world, &[("Desk", "Third")]);
        world.works("Boss", &["commit"]);
        world.works("Boss", &["machine", "add", "Desk"]);
    }
}

#[test]
fn a_new_mac_made_as_a_copy_or_from_a_part_of_an_old_one_is_no_rename() {
    let world = three("agent-copy");
    let own = "ssh = \"me@Desk\"\ndefaults.\"dev.t\".k = 1\n\n";
    let changed = "ssh = \"you@Desk\"\ndefaults.\"dev.t\".k = 5\n\n";
    let both = format!("[machine.Copy]\n{own}[machine.Desk]\n{changed}");
    edited(&world, "Boss", &format!("[machine.Desk]\n{own}"), &both);
    world.works("Boss", &["commit", "--push"]);
    agent_goes_on(&world, "Desk", "5");
    world.works("Desk", &APPLY);
}

#[test]
fn a_mac_with_an_empty_section_holds_back_too() {
    for section in ["", "profiles = [\"office\"]\n"] {
        let world = plain_macs(
            "agent-empty",
            &format!("[profile.office]\n\n[machine.Boss]\n\n[machine.Desk]\n{section}\n"),
            &["Boss", "Desk"],
        );
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        world.works("Boss", &["machine", "add", "Desk"]);
        world.works("Boss", &["commit", "--push"]);
        sync_waits(&world);
    }
}

#[test]
fn a_mac_still_called_by_the_old_name_works_on_its_own_section() {
    let world = three("agent-called");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_waits(&world);
    let said = world.works("Desk", &FOLLOW);
    assert!(said.contains("ComputerName Old"), "{said}");
    let section = |name: &str| {
        let config = world.config("Desk");
        let header = format!("[machine.{name}");
        let after = config.split(&header).skip(1);
        after
            .map(|s| s.split("[m").next().unwrap().to_string())
            .collect::<String>()
    };
    let taken = section("Desk");
    world.put("Desk/.newrc", "private\n");
    world.works("Desk", &["files", "add", ".newrc", "--to", "here"]);
    world.works("Desk", &["set", "dev.t", "k", "9", "--to", "here"]);
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "9");
    assert_eq!(section("Desk"), taken);
    assert!(section("Old").contains('9'), "{}", world.config("Desk"));
    let files = format!("{REPO}/files/machines");
    assert_eq!(world.read(&format!("{files}/Old/.newrc")), "private\n");
    assert_eq!(world.read(&format!("{files}/Desk/.newrc")), "");
    world.works("Desk", &["commit", "--push"]);
    agent_goes_on(&world, "Desk", "9");
    world.works("Desk", &FOLLOW);
    world.put("Desk/name", "Old");
    world.works("Desk", &APPLY);
    agent_goes_on(&world, "Desk", "9");
}

#[test]
fn control_goes_into_the_section_the_mac_followed_to() {
    let world = plain_macs("called-control", OFFICE, &["Boss", "Desk"]);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_is_held(&world, "Desk");
    world.works("Desk", &FOLLOW);
    let repo = world.at(REPO);
    world.works("Desk", &["projects", "add", &repo, "--control"]);
    let config = world.config("Desk");
    let control = |name: &str| {
        let section = config.split(&format!("[machine.{name}]")).nth(1).unwrap();
        section
            .split("[m")
            .next()
            .unwrap()
            .contains("control = true")
    };
    assert!(control("Old") && !control("Desk"), "{config}");
    let said = world.works("Desk", &["projects", "list"]);
    assert!(said.contains("only controls"), "{said}");
}

#[test]
fn a_mac_that_followed_and_is_told_the_old_name_holds_back() {
    let world = three("agent-told");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_waits(&world);
    world.works("Desk", &FOLLOW);
    let told = ["apply", "--all", "--yes", "--machine", "Desk"];
    let (code, said) = world.heimr("Desk", &told);
    let said = words(&said);
    assert_eq!(code, 1, "{said}");
    let why = "this Mac took the name Old after a rename, and [machine.Desk] is for another one";
    assert!(said.contains(why), "{said}");
    let back = "machine rename Old Desk --follow";
    assert!(said.contains(back), "{said}");
    assert_eq!(value(&world, "Desk"), "1");
    let named = ["--machine", "Desk"];
    let change = ["set", "dev.t", "j", "8", "--to"];
    let (code, said) = world.heimr("Desk", &[&named[..], &change, &["here"]].concat());
    assert_eq!(code, 1, "{said}");
    let way =
        "to write into [machine.Desk] from this Mac, leave out --machine and add --to machine:Desk";
    assert!(words(&said).contains(way), "{said}");
    world.works("Desk", &[&change[..], &["machine:Desk"]].concat());
    for args in [
        &["apply", "--all"][..],
        &["capture", "--all"],
        &["commit"],
        &["files", "refresh"],
        &["headless", "on"],
    ] {
        let (code, said) = world.heimr("Desk", &[&named[..], args].concat());
        let said = words(&said);
        assert_eq!(code, 1, "{args:?}: {said}");
        assert!(said.contains(why), "{args:?}: {said}");
        assert!(!said.contains("--to"), "{args:?}: {said}");
    }
    let config = world.config("Desk");
    let section = |name: &str| {
        let at = config.split(&format!("[machine.{name}]")).nth(1).unwrap();
        at.split("[m").next().unwrap().to_string()
    };
    assert!(section("Desk").contains("j = 8"), "{config}");
    assert!(!section("Old").contains("j = 8"), "{config}");
    let mut back: Vec<&str> = back.split(' ').collect();
    back.push("--yes");
    world.works("Desk", &back);
    world.works("Desk", &told);
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "3");
}

#[test]
fn a_renamed_mac_whose_section_was_removed_holds_back_and_can_follow() {
    let world = three("agent-removed");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    world.without_files_of("Boss", "Old");
    world.works("Boss", &["machine", "remove", "Old", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    agent_waits(&world);
    sync_waits(&world);
    world.works("Desk", &FOLLOW);
    world.heimr("Desk", &APPLY);
    world.agent_runs("Desk");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_in_doubt_changes_none_of_the_names_it_may_have() {
    let world = plain_macs("doubt-names", OFFICE, &["Boss", "Desk"]);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_is_held(&world, "Desk");
    let before = world.config("Desk");
    for args in [
        &["machine", "rename", "Desk", "Fourth", "--yes"][..],
        &["machine", "rename", "Old", "Fourth", "--yes"],
        &[
            "--machine",
            "Mini",
            "machine",
            "rename",
            "Old",
            "Fourth",
            "--yes",
        ],
        &["machine", "remove", "Desk", "--yes"],
        &["machine", "remove", "Old", "--yes"],
        &["profile", "assign", "office", "Old"],
        &["profile", "unassign", "office", "Desk"],
    ] {
        refused(&world, args);
    }
    assert_eq!(world.config("Desk"), before);
    world.works("Desk", &["profile", "assign", "office", "Mini"]);
    world.works("Desk", &["machine", "remove", "Mini", "--yes"]);
    world.works("Desk", &KEEP);
    world.works("Desk", &["profile", "assign", "office", "Desk"]);
}

#[test]
fn a_rename_that_was_thrown_away_does_not_make_the_next_one_that_of_this_mac() {
    let world = three("thrown-then-mini");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit"]);
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    let back = ["machine", "rename", "Old", "Desk", "--follow", "--yes"];
    world.works("Desk", &back);
    let said = world.works("Desk", &["machine", "rename", "Mini", "Old", "--yes"]);
    assert!(said.contains("On Mini, once"), "{said}");
    assert!(!said.contains("what heimr remembers"), "{said}");
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_whose_rename_was_thrown_away_takes_the_name_it_is_told() {
    let world = three("thrown-told");
    world.works("Desk", &["machine", "rename", "Desk", "Lab", "--yes"]);
    world.works("Desk", &["commit"]);
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.heimr("Desk", &["sync", "--no-status"]);
    let said = stopped(&world, "Desk", &APPLY);
    let told = ["machine", "rename", "Desk", "Old", "--follow"];
    assert!(said.contains(&told.join(" ")), "{said}");
    world.works("Desk", &[&told[..], &["--yes"]].concat());
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_told_its_name_goes_back_to_the_one_before_a_rename_that_is_gone() {
    let world = three("told-back");
    world.put("Desk/name", "somebodys-mac");
    let told = |name| ["--machine", name];
    let as_one = |name, args: &[&str]| world.works("Desk", &[&told(name)[..], args].concat());
    as_one("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    as_one("Old", &["commit"]);
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    as_one(
        "Desk",
        &["machine", "rename", "Old", "Desk", "--follow", "--yes"],
    );
    as_one("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_told_a_name_that_never_was_published_takes_the_one_it_got_since() {
    let world = three("told-unpublished");
    world.put("Desk/name", "somebodys-mac");
    world.works(
        "Desk",
        &[
            "--machine",
            "Desk",
            "machine",
            "rename",
            "Desk",
            "Lab",
            "--yes",
        ],
    );
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    world.git(REPO, &["clean", "-fdq"]);
    renamed(
        &world,
        &[("Mini", "Lab"), ("Lab", "Fourth"), ("Desk", "Old")],
    );
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Lab"]);
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet"]);
    let said = stopped(
        &world,
        "Desk",
        &[&["--machine", "Lab"], &APPLY[..]].concat(),
    );
    let told = ["machine", "rename", "Desk", "Old", "--follow"];
    assert!(said.contains(&told.join(" ")), "{said}");
    world.works(
        "Desk",
        &[&["--machine", "Lab"], &told[..], &["--yes"]].concat(),
    );
    world.works("Desk", &[&["--machine", "Old"], &APPLY[..]].concat());
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_told_the_name_from_before_a_rename_that_is_gone_goes_on() {
    let world = three("told-before");
    world.put("Desk/name", "somebodys-mac");
    let rename = ["--machine", "Desk", "machine", "rename", "Desk", "Old"];
    world.works("Desk", &[&rename[..], &["--yes"]].concat());
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    world.git(REPO, &["clean", "-fdq"]);
    let as_desk = [&["--machine", "Desk"], &APPLY[..]].concat();
    let said = stopped(&world, "Desk", &as_desk);
    let way = "heimr --machine Desk machine rename Old Desk --follow";
    assert!(said.contains(way), "{said}");
    let way: Vec<&str> = way.split(' ').skip(1).chain(["--yes"]).collect();
    world.works("Desk", &way);
    world.works("Desk", &[&["--machine", "Desk"], &APPLY[..]].concat());
    assert_eq!(value(&world, "Desk"), "1");
    edited(&world, "Boss", "k = 1", "k = 5");
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet"]);
    world.works("Desk", &[&["--machine", "Desk"], &APPLY[..]].concat());
    assert_eq!(value(&world, "Desk"), "5");
    let known = state_of_desk(&world);
    assert_eq!(known["machine"], "Desk");
    assert_eq!(known["entries"]["defaults/dev.t/k"]["value"], "i:5");
    let said = stopped(
        &world,
        "Desk",
        &[&["--machine", "Mini"], &APPLY[..]].concat(),
    );
    assert!(said.contains("belongs to Desk"), "{said}");
    assert_eq!(value(&world, "Desk"), "5");
}

#[test]
fn a_rename_of_this_mac_known_by_its_agent_alone_is_remembered() {
    let world = three("agent-alone");
    world.works("Desk", &["agent", "install"]);
    world.names_the_agent("Desk", "Desk");
    forgets_whose_state_it_is(&world, "Desk");
    world.put("Desk/name", "somebodys-mac");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit"]);
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    let mini = "[machine.Old]\ndefaults.\"dev.t\".k = 9\n\n[machine.Mini]";
    edited(&world, "Desk", "[machine.Mini]", mini);
    let said = stopped(
        &world,
        "Desk",
        &[&["--machine", "Old"], &APPLY[..]].concat(),
    );
    assert!(said.contains("was reverted"), "{said}");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_whose_name_went_to_another_one_is_asked_and_told_who_has_it() {
    let world = three("name-taken");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    world.works("Desk", &APPLY);
    world.works("Boss", &["sync", "--no-status"]);
    let old = world.config("Boss");
    let old = old.split("[machine.Old]\n").nth(1).unwrap();
    let old = old.split("\n\n").next().unwrap();
    edited(&world, "Boss", &format!("[machine.Old]\n{old}\n"), "");
    without_the_files_of_old(&world);
    world.works("Boss", &["commit"]);
    renamed(&world, &[("Mini", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    let said = stopped(&world, "Desk", &["sync"]);
    assert!(said.contains("machine rename Old Mini --keep"), "{said}");
    let told = "[machine.Mini] was renamed to [machine.Old], so heimr cannot determine whether that section is still for this Mac";
    assert!(said.contains(told), "{said}");
    stopped(&world, "Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
    let keep = ["machine", "rename", "Old", "Mini", "--keep", "--yes"];
    world.works("Desk", &keep);
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "2");
}

fn state_of_desk(world: &World) -> serde_json::Value {
    let folder = "Desk/Library/Application Support/heimr";
    let found = std::fs::read_dir(world.dir.join(folder)).unwrap().flatten();
    let mut names = found.map(|f| f.file_name().to_string_lossy().into_owned());
    let is_state = |name: &String| name.starts_with("state-") && name.ends_with(".json");
    let file = format!("{folder}/{}", names.find(is_state).unwrap());
    serde_json::from_str(&world.read(&file)).unwrap()
}

#[test]
fn another_name_on_the_command_line_leaves_the_state_with_its_mac() {
    let world = three("whose-state");
    world.put("Desk/.newrc", "private\n");
    let before = state_of_desk(&world);
    let follow = ["machine", "rename", "Desk", "Mini", "--follow"];
    for args in [
        &APPLY[..],
        &["files", "add", ".newrc", "--to", "here"],
        &["undo", "--yes"],
    ] {
        let said = stopped(&world, "Desk", &[&["--machine", "Mini"], args].concat());
        let told = "what heimr remembers on this Mac belongs to Desk";
        assert!(
            said.contains(told) && said.contains(&follow.join(" ")),
            "{said}"
        );
    }
    let (_, said) = world.heimr("Desk", &["--machine", "Mini", "agent", "run"]);
    assert!(words(&said).contains("belongs to Desk"), "{said}");
    let set = ["set", "dev.t", "k", "7", "--to", "here"];
    world.works("Desk", &[&["--machine", "Mini"], &set[..]].concat());
    world.heimr("Desk", &["--machine", "Mini", "capture", "--yes"]);
    assert_eq!(state_of_desk(&world), before);
    assert_eq!(value(&world, "Desk"), "1");
    world.works("Desk", &[&follow[..], &["--yes"]].concat());
    world.works("Desk", &[&["--machine", "Mini"], &APPLY[..]].concat());
    assert_eq!(state_of_desk(&world)["machine"], "Mini");
}

#[test]
fn keep_is_refused_without_a_rename_and_for_another_mac() {
    let world = three("agent-keep");
    let (code, said) = world.heimr("Desk", &KEEP);
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("no note of a rename from Desk to Old"),
        "{said}"
    );
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    world.heimr("Mini", &["sync"]);
    let (code, said) = world.heimr("Mini", &KEEP);
    assert_eq!(code, 1, "{said}");
    assert!(
        words(&said).contains("heimr knows this one as Mini"),
        "{said}"
    );
}

fn key(world: &World, name: &str) -> String {
    let at = world.at(name);
    let made = world
        .command("", "ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f", &at])
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", text(&made));
    world.read(&format!("{name}.pub"))
}

#[test]
fn an_unsigned_rename_is_told_as_unsigned() {
    let world = three("agent-unsigned");
    let allowed = format!("test@example.invalid {}", key(&world, "allowed"));
    world.put("signers", &allowed);
    let config = world.read("gitconfig");
    let signs = format!(
        "[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {}\n",
        world.at("allowed.pub")
    );
    world.put("gitconfig", &format!("{config}{signs}"));
    let sign = ["commit", "--quiet", "--allow-empty", "-S", "-m", "signed"];
    let boss = "Boss/.config/heimr/repo";
    world.git(boss, &sign);
    world.git(boss, &["push", "--quiet"]);
    world.git(REPO, &["pull", "--quiet"]);
    let signers = world.at("signers");
    let signed = [&ALLOW[..], &["--require-signed", "--signers", &signers]].concat();
    world.works("Desk", &signed);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    let (_, said) = world.agent_runs("Desk");
    assert!(said.contains("is not signed by an allowed key"), "{said}");
    assert!(!said.contains("--keep"), "{said}");
}

fn private_of_desk(world: &World) {
    world.put("Desk/.newrc", "private\n");
    world.works("Desk", &["files", "add", ".newrc", "--to", "here"]);
    edited(
        world,
        "Desk",
        "ssh = \"me@desk\"\n",
        "ssh = \"me@desk\"\nprofiles = [\"office\"]\n",
    );
    world.works("Desk", &["commit"]);
}

const OFFICE: &str = "[profile.office]\n\n[machine.Boss]\n\n[machine.Desk]\nssh = \"me@desk\"\n\n[machine.Mini]\nssh = \"me@mini\"\n";

fn held_by(world: &World, mac: &str, name: &str) -> (bool, bool) {
    let config = world.config(mac);
    let section = config.split(&format!("[machine.{name}]")).nth(1);
    let section = section.unwrap_or_default();
    let section = section.split("[m").next().unwrap();
    let file = format!("{mac}/.config/heimr/repo/files/machines/{name}/.newrc");
    (section.contains("office"), world.read(&file) == "private\n")
}

fn go_along(world: &World, new: &str, taken: &str) -> String {
    let (_, said) = world.heimr("Desk", &["sync"]);
    let named = format!("[machine.Desk] was renamed to [machine.{new}] on origin/main");
    assert!(words(&said).contains(&named), "{said}");
    assert!(said.contains("not pushed yet"), "{said}");
    assert!(!said.contains("commit --push"), "{said}");
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    assert_eq!(held_by(world, "Desk", new), (true, true));
    assert_eq!(held_by(world, "Desk", taken), (false, false));
    let follow = ["machine", "rename", "Desk", new, "--follow", "--yes"];
    world.works("Desk", &follow);
    world.works("Desk", &["commit", "--push"]);
    world.works("Boss", &["sync", "--no-status"]);
    assert_eq!(held_by(world, "Boss", new), (true, true));
    assert_eq!(held_by(world, "Boss", taken), (false, false));
    words(&said)
}

#[test]
fn commits_of_a_renamed_mac_move_to_its_new_section() {
    let world = plain_macs("private", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    go_along(&world, "Old", "Desk");
}

fn in_a_subfolder(name: &str) -> World {
    let macs = ["Boss", "Desk"];
    let world = World::new(name, &format!("{OFFICE}{MANAGE}"), &macs);
    std::fs::create_dir(world.dir.join("seed/macs")).unwrap();
    world.git("seed", &["mv", "heimr.toml", "files", "macs"]);
    world.git("seed", &["commit", "--quiet", "-m", "move"]);
    world.git("seed", &["push", "--quiet"]);
    for mac in macs {
        let repo = format!("{mac}/.config/heimr/repo");
        let whole = format!("{mac}/whole");
        world.git(&repo, &["pull", "--quiet", "--ff-only"]);
        std::fs::rename(world.dir.join(&repo), world.dir.join(&whole)).unwrap();
        std::os::unix::fs::symlink(world.dir.join(whole).join("macs"), world.dir.join(&repo))
            .unwrap();
        world.works(mac, &APPLY);
    }
    world
}

#[test]
fn commits_move_where_heimr_toml_is_in_a_subfolder() {
    let world = in_a_subfolder("sub-commits");
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    go_along(&world, "Old", "Desk");
}

#[test]
fn a_new_dotfile_waits_where_heimr_toml_is_in_a_subfolder() {
    let world = in_a_subfolder("sub-file");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    own_file(&world);
    let told = "uncommitted changes are in macs/files/machines/Desk/.newrc";
    waits_with_its_new_file(&world, told);
    let said = words(&world.works("Desk", &["sync"]));
    assert!(said.contains("machine rename Desk Old --follow"), "{said}");
    world.works("Desk", &FOLLOW);
    world.works("Desk", &["commit", "--push"]);
    assert!(held_by(&world, "Desk", "Old").1);
    assert_eq!(held_by(&world, "Desk", "Desk"), (false, false));
}

#[test]
fn a_committed_note_stays_where_heimr_toml_is_in_a_subfolder() {
    let world = in_a_subfolder("sub-note");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    edited(&world, "Boss", "[machine.Old]\nssh = \"me@desk\"\n", "");
    let said = words(&world.works("Boss", &["commit", "--push"]));
    assert!(!said.contains("reverted"), "{said}");
    let listed = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    assert!(listed.contains("macs/.heimr/renames/0001-"), "{listed}");
    give_desk_away(&world);
    sync_waits(&world);
}

#[test]
fn commits_for_names_that_were_swapped_stay_where_they_are() {
    let world = plain_macs("private-both", OFFICE, &["Boss", "Desk", "Mini"]);
    private_of_desk(&world);
    let mini = "ssh = \"me@mini\"\n";
    edited(&world, "Desk", mini, &format!("{mini}control = false\n"));
    world.works("Desk", &["commit"]);
    renamed(
        &world,
        &[("Desk", "Old"), ("Mini", "Desk"), ("Old", "Mini")],
    );
    world.works("Boss", &["commit", "--push"]);
    takes_nothing(&world, "there was a [machine.Desk] again since");
}

#[test]
fn commits_in_a_shallow_clone_move_too() {
    let world = plain_macs("private-shallow", OFFICE, &["Boss"]);
    let origin = format!("file://{}", world.at("origin.git"));
    world.git("", &["clone", "--quiet", "--depth", "1", &origin, REPO]);
    world.put("Desk/name", "Desk");
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    go_along(&world, "Old", "Desk");
}

#[test]
fn a_commit_pushed_under_the_old_name_moves_when_the_rename_is_pushed() {
    for taken_again in [false, true] {
        let world = plain_macs("orphan", OFFICE, &["Boss", "Desk"]);
        private_of_desk(&world);
        world.works("Desk", &["commit", "--push"]);
        renamed(&world, &[("Desk", "Old")]);
        if taken_again {
            world.works("Boss", &["commit"]);
            world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
            let said = stopped(&world, "Boss", &["commit", "--push"]);
            let named = "[machine.Desk] was renamed to [machine.Old] by this Mac's commits, and there was a [machine.Desk] again since";
            assert!(said.contains(named), "{said}");
            assert!(said.contains(CANNOT_TELL), "{said}");
            continue;
        }
        let said = world.works("Boss", &["commit", "--push"]);
        let named = "[machine.Desk] was renamed to [machine.Old] by this Mac's commits";
        assert!(said.contains(named), "{said}");
        assert_eq!(held_by(&world, "Boss", "Old"), (true, true));
        world.heimr("Desk", &["sync"]);
        world.works("Desk", &FOLLOW);
        world.put("Desk/name", "Old");
        let said = world.works("Desk", &["status"]);
        assert!(said.contains("Everything in sync on Old"), "{said}");
        let left = world.read(&format!("{REPO}/files/machines/Desk/.newrc"));
        assert_eq!(left, "");
    }
}

#[test]
fn commits_for_a_renamed_profile_move_with_it() {
    let world = with_a_profile("private-profile");
    let kept = "files/profiles/office/.newrc";
    world.put(&format!("{REPO}/{kept}"), "private\n");
    edited(&world, "Desk", "me@{name}", "you@{name}");
    world.works("Desk", &["commit"]);
    world.works("Boss", &["profile", "rename", "office", "work", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Desk", &["commit", "--push"]);
    let named = "[profile.office] was renamed to [profile.work] on origin/main";
    assert!(said.contains(named), "{said}");
    let config = world.config("Desk");
    let work = config.split("[profile.work]").nth(1).unwrap();
    assert!(work.contains("you@{name}"), "{config}");
    assert_eq!(config.matches("@{name}").count(), 1, "{config}");
    assert_eq!(world.read(&format!("{REPO}/{kept}")), "");
    let moved = format!("{REPO}/files/profiles/work/.newrc");
    assert_eq!(world.read(&moved), "private\n");
}

#[test]
fn a_profile_that_was_split_takes_the_commits_as_before() {
    let values = |names: &str| {
        let lines = names
            .chars()
            .map(|k| format!("defaults.\"dev.t\".{k} = 1\n"));
        lines.collect::<String>()
    };
    let office = |names: &str| format!("[profile.office]\n{}", values(names));
    let sections = "\n[machine.Boss]\n\n[machine.Desk]\nprofiles = [\"office\"]\n";
    let world = plain_macs(
        "split",
        &format!("{}{sections}", office("abcde")),
        &["Boss", "Desk"],
    );
    edited(&world, "Desk", &values("e"), &values("ef"));
    world.works("Desk", &["commit"]);
    let split = format!("{}\n[profile.dev]\n{}", office("ab"), values("cde"));
    edited(&world, "Boss", &office("abcde"), &split);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["commit", "--push"]);
    let config = world.config("Desk");
    let dev = config.split("[profile.dev]").nth(1).unwrap();
    assert!(!dev.contains(&values("f")), "{config}");
    assert!(config.contains(&values("f")), "{config}");
}

#[test]
fn a_name_that_only_changes_its_case_takes_the_dotfiles_along() {
    let sections = OFFICE.replace("machine.Desk", "machine.desk");
    let world = plain_macs("case-only", &sections, &["Boss"]);
    let origin = world.at("origin.git");
    world.git("", &["clone", "--quiet", &origin, REPO]);
    world.put("Desk/name", "desk");
    private_of_desk(&world);
    renamed(&world, &[("desk", "Desk")]);
    world.works("Boss", &["commit", "--push"]);
    world.heimr("Desk", &["sync"]);
    assert_eq!(held_by(&world, "Desk", "Desk"), (true, true));
    let files = world.git(REPO, &["ls-files", "files"]);
    assert_eq!(
        files,
        "files/machines/Boss/.own\nfiles/machines/Desk/.newrc"
    );
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
}

#[test]
fn an_edited_dotfile_goes_along_with_the_rename() {
    let world = plain_macs("edited", OFFICE, &["Boss", "Desk"]);
    world.put(&format!("{REPO}/files/machines/Desk/.own"), "edited\n");
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.heimr("Desk", &["sync"]);
    let moved = format!("{REPO}/files/machines/Old/.own");
    assert_eq!(world.read(&moved), "edited\n");
}

fn left_alone(world: &World, parts: &[&str]) {
    let (tip, config) = (
        world.git(REPO, &["rev-parse", "HEAD"]),
        world.config("Desk"),
    );
    for side in ["remote", "local"] {
        let (code, said) = world.heimr("Desk", &["sync", "--prefer", side, "--no-status"]);
        assert_eq!(code, 1, "{said}");
        let said = words(&said);
        for part in parts {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(!said.contains("no [machine.Desk] section"), "{said}");
        assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), tip);
        assert_eq!(world.config("Desk"), config);
        assert_eq!(world.git(REPO, &["status", "--short"]), "");
    }
}

#[test]
fn a_dotfile_edited_on_both_sides_of_a_rename_is_named_with_the_rename() {
    let world = plain_macs("edited-twice", OFFICE, &["Boss", "Desk"]);
    world.put(&format!("{REPO}/files/machines/Desk/.own"), "here\n");
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.put("Boss/.config/heimr/repo/files/machines/Old/.own", "there\n");
    world.works("Boss", &["commit", "--push"]);
    left_alone(
        &world,
        &[
            "files/machines/Old/.own was edited here and on origin/main",
            "[machine.Desk] was renamed to [machine.Old] on origin/main",
            "files/machines/Old is files/machines/Desk on the other side",
        ],
    );
}

#[test]
fn a_new_name_that_is_taken_here_stops_before_anything_is_mixed() {
    let world = plain_macs("private-taken", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    world.works("Desk", &["machine", "add", "Old"]);
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    let why = "[machine.Desk] was renamed to [machine.Old] on origin/main, and [machine.Old] is there on the other side already";
    left_alone(&world, &[why]);
}

#[test]
fn a_new_name_given_to_another_mac_here_is_not_mixed_with_the_renamed_one() {
    let world = plain_macs("private-third", OFFICE, &["Boss", "Desk"]);
    world.works("Desk", &["machine", "add", "Old", "--profile", "office"]);
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    left_alone(
        &world,
        &["[machine.Old] is there on the other side already"],
    );
}

#[test]
fn a_rename_made_on_both_macs_leaves_the_new_mac_alone() {
    for given_away in [false, true] {
        let world = plain_macs("private-same", OFFICE, &["Boss", "Desk"]);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit", "--push"]);
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        world.works("Desk", &["commit"]);
        world.put("Desk/.newrc", "private\n");
        world.works("Desk", &["files", "add", ".newrc", "--to", "here"]);
        world.works("Desk", &["commit"]);
        if given_away {
            world.works("Desk", &["machine", "add", "Desk", "--ssh", "me@new"]);
            world.works("Desk", &["commit"]);
            let said = stopped(&world, "Desk", &["commit", "--push"]);
            assert!(said.contains(CANNOT_TELL), "{said}");
            continue;
        }
        world.works("Desk", &["commit", "--push"]);
        let config = world.config("Desk");
        assert_eq!(config.matches("[machine.Old]").count(), 1, "{config}");
        assert!(!config.contains("[machine.Desk]"), "{config}");
        assert_eq!(held_by(&world, "Desk", "Old"), (false, true));
    }
}

#[test]
fn a_profile_given_to_a_mac_is_given_under_its_new_name() {
    let world = with_a_profile("private-given");
    world.works("Desk", &["profile", "assign", "office", "Desk"]);
    world.works("Desk", &["commit"]);
    world.works("Boss", &["profile", "rename", "office", "work", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["commit", "--push"]);
    let config = world.config("Desk");
    assert_eq!(
        config.matches("profiles = [\"work\"]").count(),
        2,
        "{config}"
    );
}

#[test]
fn files_that_lie_in_the_new_folder_stop_the_move() {
    let world = plain_macs("private-files", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    world.put(&format!("{REPO}/files/machines/Old/.stray"), "stray\n");
    world.git(REPO, &["add", "files/machines/Old"]);
    world.git(REPO, &["commit", "--quiet", "-m", "stray"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    left_alone(
        &world,
        &["files are in files/machines/Old on the other side already"],
    );
}

#[test]
fn a_section_renamed_to_two_names_stops_the_sync() {
    let world = plain_macs("private-two", OFFICE, &["Boss", "Desk"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["machine", "rename", "Desk", "Study", "--yes"]);
    world.works("Desk", &["commit"]);
    left_alone(
        &world,
        &["one of the names was renamed on the other side already"],
    );
}

#[test]
fn renames_of_two_macs_come_together_without_a_conflict() {
    let world = plain_macs("two-renames", OFFICE, &["Boss", "Desk", "Mini"]);
    renamed(&world, &[("Mini", "Small")]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    world.works("Boss", &["sync", "--no-status"]);
    let config = world.config("Boss");
    for section in ["[machine.Small]", "[machine.Old]"] {
        assert!(config.contains(section), "{config}");
    }
    let listed = world.git("Boss/.config/heimr/repo", &["ls-files", ".heimr"]);
    assert_eq!(listed.lines().count(), 2, "{listed}");
    world.works("Mini", &["sync", "--no-status"]);
    world.works(
        "Mini",
        &["machine", "rename", "Mini", "Small", "--follow", "--yes"],
    );
}

#[test]
fn a_rename_is_committed_where_git_ignores_hidden_folders() {
    let world = plain_macs("hidden", OFFICE, &["Boss", "Desk"]);
    world.put("ignored", ".heimr\n");
    let ignored = world.at("ignored");
    let config = world.read("gitconfig");
    let with = format!("{config}[core]\n\texcludesFile = {ignored}\n");
    world.put("gitconfig", &with);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    sync_waits(&world);
}

#[test]
fn a_note_of_a_rename_that_heimr_did_not_write_is_passed_over() {
    let world = three("agent-odd");
    renamed(&world, &[("Desk", "Old")]);
    let folder = "Boss/.config/heimr/repo/.heimr/renames";
    let found = std::fs::read_dir(world.dir.join(folder)).unwrap();
    let real = found.flatten().next().unwrap().path();
    let text = std::fs::read_to_string(&real).unwrap();
    std::fs::remove_file(&real).unwrap();
    let odd = "0001-0123456789ab.toml";
    let long = format!("{text}#{}\n", "x".repeat(5000));
    for (name, content) in [
        ("1.toml", text.clone()),
        ("0001-0123456789ab.txt", text.clone()),
        ("x001-0123456789ab.toml", text.clone()),
        (odd, text.replace("\"Old\"", "\"a\\u001bb\"")),
        (odd, text.replace("\"Old\"", "\"-x\"")),
        (odd, text.replace("\"machine\"", "\"base\"")),
        (odd, text.replace("\"Old\"", "\"Desk\"")),
        (odd, "not toml".to_string()),
        (odd, long),
    ] {
        let at = format!("{folder}/{name}");
        world.put(&at, &content);
        give_desk_away_once(&world);
        let (_, said) = world.agent_runs("Desk");
        assert!(!said.contains("--keep"), "{name} {content}: {said}");
        std::fs::remove_file(world.dir.join(&at)).unwrap();
    }
    world.put(&format!("{folder}/{odd}"), &text);
    give_desk_away_once(&world);
    let (_, said) = world.agent_runs("Desk");
    names_both(&said);
}

#[test]
fn a_rename_by_hand_is_left_to_the_people() {
    let world = three("agent-hand");
    renamed_by_hand(
        &world,
        "Boss",
        &["machine", "rename", "Desk", "Old", "--yes"],
    );
    give_desk_away(&world);
    agent_goes_on(&world, "Desk", "3");
}

const BOSS: &str = "Boss/.config/heimr/repo";

fn taken_back(world: &World) {
    renamed(world, &[("Desk", "Old")]);
    world.git(BOSS, &["checkout", "--quiet", "--", "heimr.toml"]);
}

fn own_file(world: &World) {
    world.put("Desk/.newrc", "private\n");
    world.works("Desk", &["files", "add", ".newrc", "--to", "here"]);
}

fn pushed_as(world: &World, name: &str) {
    let listed = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    let found: Vec<&str> = listed.lines().filter(|l| l.ends_with(".newrc")).collect();
    assert_eq!(found, [format!("files/machines/{name}/.newrc")]);
}

#[test]
fn a_rename_taken_back_by_hand_asks_the_mac_only_after_a_push() {
    for pushed in [false, true] {
        let world = three("back-hand");
        if pushed {
            renamed(&world, &[("Desk", "Old")]);
            world.works("Boss", &["commit", "--push"]);
            edited(&world, "Boss", "[machine.Old]", "[machine.Desk]");
        } else {
            taken_back(&world);
            edited(&world, "Boss", ".k = 2", ".k = 4");
            stopped(&world, "Boss", &["commit", "--push"]);
            let files = world.dir.join(BOSS).join("files/machines");
            std::fs::rename(files.join("Old"), files.join("Desk")).unwrap();
            std::fs::remove_dir_all(world.dir.join(BOSS).join(".heimr")).unwrap();
        }
        world.works("Boss", &["commit", "--push"]);
        if pushed {
            sync_waits(&world);
            world.works("Desk", &KEEP);
        } else {
            world.works("Desk", &["sync"]);
        }
        agent_goes_on(&world, "Desk", "1");
        own_file(&world);
        world.works("Desk", &["commit", "--push"]);
        pushed_as(&world, "Desk");
    }
}

#[test]
fn a_rename_whose_new_section_is_gone_since_stops_before_anything_moves() {
    let world = three("back-on");
    own_file(&world);
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    edited(&world, "Boss", "[machine.Old]", "[machine.Third]");
    world.works("Boss", &["commit", "--push"]);
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    let told = "[machine.Desk] was renamed to [machine.Old] on origin/main, and [machine.Old] was taken out since";
    assert!(said.contains(told), "{said}");
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let kept = world.git(REPO, &["rev-parse", "--short=10", "HEAD"]);
    goes_every_told_way(&world, &said);
    let now = |rev: &str| world.git(REPO, &["rev-parse", rev]);
    assert_eq!(now(&format!("heimr-kept-{kept}")), before);
    assert_eq!(now("HEAD"), now("origin/main"));
}

fn waits_with_its_new_file(world: &World, told: &str) {
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(world, "Desk", &["sync"]);
    assert!(said.contains(told), "{said}");
    assert!(
        said.contains("commit them with `heimr commit`, then try again"),
        "{said}"
    );
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
    world.works("Desk", &["commit"]);
}

#[test]
fn a_new_dotfile_that_is_not_committed_yet_goes_along_with_a_rename() {
    let world = three("file-waits");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    own_file(&world);
    let told = "[machine.Desk] was renamed to [machine.Old] there, and uncommitted changes are in files/machines/Desk/.newrc";
    waits_with_its_new_file(&world, told);
    let said = words(&world.works("Desk", &["sync"]));
    assert!(said.contains("machine rename Desk Old --follow"), "{said}");
    world.works("Desk", &FOLLOW);
    world.works("Desk", &["commit", "--push"]);
    pushed_as(&world, "Old");
}

#[test]
fn a_new_dotfile_keeps_the_agent_from_taking_a_name_that_was_given_away() {
    let world = three("file-agent");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    own_file(&world);
    let told = "[machine.Desk] was renamed to [machine.Old] there, and uncommitted changes are in files/machines/Desk/.newrc";
    let (_, said) = world.agent_runs("Desk");
    assert!(words(&said).contains(told), "{said}");
    waits_with_its_new_file(&world, told);
    takes_nothing(&world, "and there was a [machine.Desk] again since");
}

#[test]
fn a_note_with_a_high_number_hides_no_later_rename() {
    for number in ["999999999", "18446744073709551614", "1001"] {
        let world = three(&format!("high-{number}"));
        let last = format!("{BOSS}/.heimr/renames/{number}-0123456789ab.toml");
        world.put(
            &last,
            "group = \"machine\"\nfrom = \"Gone\"\nto = \"Away\"\n",
        );
        world.git(BOSS, &["add", ".heimr"]);
        world.git(BOSS, &["commit", "--quiet", "-m", "note"]);
        renamed(&world, &[("Desk", "Old")]);
        give_desk_away(&world);
        names_both(&sync_is_held(&world, "Desk"));
        assert_eq!(value(&world, "Desk"), "1", "{number}");
    }
}

#[test]
fn a_mac_that_got_the_old_name_by_another_way_does_not_get_a_file_of_the_first() {
    for way in ["renamed", "in one commit", "added"] {
        let world = three(&format!("third-way-{}", way.replace(' ', "-")));
        let commit = || {
            if way != "in one commit" {
                world.works("Boss", &["commit"]);
            }
        };
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        world.heimr("Boss", &["machine", "remove", "Old", "--yes"]);
        std::fs::remove_dir_all(world.dir.join(BOSS).join("files/machines/Old")).unwrap();
        commit();
        if way == "added" {
            world.works("Boss", &["machine", "add", "Old", "--ssh", "me@new"]);
        } else {
            renamed(&world, &[("Mini", "Old")]);
        }
        commit();
        renamed(&world, &[("Old", "Desk")]);
        world.works("Boss", &["commit", "--push"]);
        own_file(&world);
        let (code, said) = world.heimr("Desk", &["sync"]);
        assert_eq!(code, 1, "{way}: {said}");
        let told = "[machine.Desk] was renamed to [machine.Old] there, and uncommitted changes are in files/machines/Desk/.newrc";
        assert!(words(&said).contains(told), "{way}: {said}");
        for _ in 0..2 {
            let (code, said) = world.heimr("Desk", &["commit", "--push"]);
            assert_eq!(code, 1, "{way}: {said}");
        }
        let listed = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
        assert!(!listed.contains(".newrc"), "{way}: {listed}");
        assert_eq!(value(&world, "Desk"), "1", "{way}");
    }
}

#[test]
fn a_note_with_a_number_nobody_reaches_does_not_take_the_order_from_the_others() {
    let world = three("order");
    let boss = "Boss/.config/heimr/repo";
    let last = format!("{boss}/.heimr/renames/{}-0123456789ab.toml", u64::MAX);
    let text = "group = \"machine\"\nfrom = \"Gone\"\nto = \"Away\"\n";
    world.put(&last, text);
    world.git(boss, &["add", ".heimr"]);
    world.git(boss, &["commit", "--quiet", "-m", "note"]);
    let swap = [("Desk", "Between"), ("Mini", "Desk"), ("Between", "Mini")];
    renamed(&world, &swap);
    let notes = std::fs::read_dir(world.dir.join(boss).join(".heimr/renames")).unwrap();
    let notes = notes.map(|f| f.unwrap().file_name().into_string().unwrap());
    let mut numbers: Vec<String> = notes.map(|f| f[..5].to_string()).collect();
    numbers.sort();
    assert_eq!(numbers, ["0001-", "0002-", "0003-", "18446"]);
    world.works("Boss", &["commit", "--push"]);
    for (mac, now) in [("Desk", "Mini"), ("Mini", "Desk")] {
        let said = sync_is_held(&world, mac);
        let way = format!("heimr machine rename {mac} {now} --follow");
        assert!(words(&said).contains(&way), "{said}");
    }
}

#[test]
fn a_new_dotfile_waits_for_a_swap_that_is_named_by_its_ends() {
    let world = three("file-swap");
    renamed(
        &world,
        &[("Desk", "Between"), ("Mini", "Desk"), ("Between", "Mini")],
    );
    world.works("Boss", &["commit", "--push"]);
    own_file(&world);
    let told = "[machine.Desk] was renamed to [machine.Mini] there, and uncommitted changes are in files/machines/Desk/.newrc";
    waits_with_its_new_file(&world, told);
}

#[test]
fn a_new_dotfile_does_not_wait_for_a_name_that_came_back() {
    let world = three("file-and-back");
    renamed(&world, &[("Desk", "Old"), ("Old", "Desk")]);
    world.works("Boss", &["commit", "--push"]);
    own_file(&world);
    let said = world.works("Desk", &["sync"]);
    assert!(!said.contains("uncommitted"), "{said}");
    assert_eq!(
        world.git(REPO, &["rev-parse", "HEAD"]),
        world.git(REPO, &["rev-parse", "origin/main"])
    );
    let status = world.git(REPO, &["status", "--short"]);
    assert_eq!(status, "?? files/machines/Desk/.newrc");
}

#[test]
fn a_new_dotfile_of_a_renamed_profile_goes_along_too() {
    let config = OFFICE.replace("\"me@desk\"\n", "\"me@desk\"\nprofiles = [\"office\"]\n");
    let world = plain_macs("file-profile", &config, &["Boss", "Desk"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit", "--push"]);
    world.put("Desk/.newrc", "private\n");
    let add = ["files", "add", ".newrc", "--to", "profile:office"];
    world.works("Desk", &add);
    let told = "[profile.office] was renamed to [profile.work] there, and uncommitted changes are in files/profiles/office/.newrc";
    waits_with_its_new_file(&world, told);
    world.works("Desk", &["commit", "--push"]);
    let files = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    assert!(files.contains("files/profiles/work/.newrc"), "{files}");
    assert!(!files.contains("profiles/office"), "{files}");
}

#[test]
fn a_new_dotfile_that_a_managed_rule_hides_goes_along_too() {
    let config = OFFICE.replace("\"me@desk\"\n", "\"me@desk\"\nprofiles = [\"office\"]\n");
    let world = plain_macs("file-hidden", &config, &["Boss", "Desk"]);
    let add = |file: &str| {
        world.works(
            "Desk",
            &["files", "add", file, "--to", "profile:office", "--yes"],
        );
    };
    world.put("Desk/.config/tool/.gitignore", "local.json\n");
    add(".config/tool/.gitignore");
    world.works("Desk", &["commit", "--push"]);
    world.works("Boss", &["sync", "--no-status"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit", "--push"]);
    world.put("Desk/.config/tool/local.json", "private\n");
    add(".config/tool/local.json");
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let told = "[profile.office] was renamed to [profile.work] there, and uncommitted changes are in files/profiles/office/.config/tool/local.json";
    waits_with_its_new_file(&world, told);
    world.works("Desk", &["commit", "--push"]);
    let files = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    let moved = "files/profiles/work/.config/tool/local.json";
    assert!(files.contains(moved), "{files}");
    assert!(!files.contains("profiles/office"), "{files}");
}

#[test]
fn a_mac_that_took_a_rename_writes_nothing_under_the_old_name() {
    let world = three("took-only");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    let follow = "heimr machine rename Desk Old --follow";
    let said = words(&world.works("Desk", &["sync"]));
    assert!(said.contains(follow) && !said.contains("--to"), "{said}");
    let said = words(&world.works("Desk", &["status"]));
    assert!(said.contains(follow) && !said.contains("--to"), "{said}");
    world.put("Desk/.newrc", "private\n");
    let before = world.config("Desk");
    for args in [
        &APPLY[..],
        &["files", "add", ".newrc", "--to", "here"],
        &["set", "dev.t", "k", "9", "--to", "here"],
        &["capture", "--to", "here", "--yes"],
        &["commit", "--push"],
    ] {
        let said = stopped(&world, "Desk", args);
        let told =
            "[machine.Desk] was renamed to [machine.Old], and this Mac still uses the old name";
        assert!(said.contains(told) && said.contains(follow), "{said}");
        assert!(!said.contains("capture --to here"), "{said}");
        assert!(
            said.contains("heimr machine add Desk gives this one"),
            "{said}"
        );
    }
    assert_eq!(world.config("Desk"), before);
    assert_eq!(world.git(REPO, &["status", "--short"]), "");
    let told = world.command("Desk", env!("CARGO_BIN_EXE_heimr"));
    let mut told = told;
    let out = told.env("HEIMR_MACHINE", "Desk").arg("plan").output();
    let said = words(&text(&out.unwrap()));
    assert!(said.contains(follow), "{said}");
    world.works("Desk", &FOLLOW);
    own_file(&world);
    world.works("Desk", &["commit", "--push"]);
    pushed_as(&world, "Old");
}

#[test]
fn another_mac_that_wants_the_freed_name_gets_a_section_as_told() {
    let world = three("took-other");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    world.works("Desk", &["machine", "add", "Desk"]);
    refused(&world, &APPLY);
    world.works("Desk", &KEEP);
    world.works("Desk", &APPLY);
}

#[test]
fn an_outdated_follow_names_the_one_that_works() {
    let world = three("follow-late");
    renamed(&world, &[("Desk", "Old"), ("Old", "Third")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Old"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let said = stopped(&world, "Desk", &FOLLOW);
    let works = "`heimr machine rename Desk Third --follow` takes the name here";
    assert!(said.contains(works), "{said}");
    let said = words(&world.works("Desk", &["status"]));
    assert!(
        said.contains("machine rename Desk Third --follow"),
        "{said}"
    );
    let third = ["machine", "rename", "Desk", "Third", "--follow", "--yes"];
    world.works("Desk", &third);
    world.works("Desk", &third);
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_that_renames_itself_before_its_first_apply_keeps_its_section() {
    let config = format!("{OFFICE}\n{MANAGE}");
    let world = World::new("first-name", &config, &["Boss", "Desk"]);
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    world.works("Boss", &["sync", "--no-status"]);
    give_desk_away(&world);
    world.works("Desk", &["sync"]);
    own_file(&world);
    world.works("Desk", &["commit", "--push"]);
    pushed_as(&world, "Old");
}

const HANGS: &str = r#"#!/bin/bash
at=$(dirname "$0")/../signing
echo x >> "$at"
if [ "$(wc -l < "$at")" -lt "$(cat "$at-hangs")" ]; then
  printf '\n[GNUPG:] SIG_CREATED \n' >&2
  echo signature
  exit 0
fi
echo "$PPID $$" > "$at-pids"
exec /bin/sleep 60
"#;

fn stopped_while_signing(world: &World, mac: &str, at: u8) {
    let config = world.read("gitconfig");
    let signs = config.replace("gpgsign = false", "gpgsign = true");
    let tool = world.at("bin/hangs");
    world.put("bin/hangs", HANGS);
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    world.put("gitconfig", &format!("{signs}[gpg]\n\tprogram = {tool}\n"));
    world.put("signing-hangs", &at.to_string());
    let mut run = world.command(mac, env!("CARGO_BIN_EXE_heimr"));
    run.args(["sync", "--no-status"]).stdin(Stdio::null());
    run.stdout(Stdio::null()).stderr(Stdio::null());
    let mut run = run.spawn().unwrap();
    for _ in 0..600 {
        if !world.read("signing-pids").trim().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    run.kill().unwrap();
    run.wait().unwrap();
    let pids = world.read("signing-pids");
    assert_eq!(pids.split_whitespace().count(), 2, "{pids}");
    let kill = [&["-9"][..], &pids.split_whitespace().collect::<Vec<_>>()].concat();
    world.command(mac, "/bin/kill").args(kill).output().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    world.put("gitconfig", &config);
}

fn goes_back_as_told(world: &World, mac: &str, at: u8) {
    let repo = format!("{mac}/.config/heimr/repo");
    let before = world.git(&repo, &["rev-parse", "main"]);
    stopped_while_signing(world, mac, at);
    assert_eq!(world.git(&repo, &["rev-parse", "main"]), before, "{at}");
    let said = stopped(world, mac, &["sync"]);
    assert!(said.contains("main still has them as they were"), "{said}");
    assert!(!said.contains("stash"), "{said}");
    let ways = said.split('`').skip(1).step_by(2);
    for way in ways.filter(|way| way.starts_with("git ")) {
        let args: Vec<&str> = way.split(' ').skip(1).collect();
        world.git("", &args);
    }
    assert_eq!(
        world.git(&repo, &["symbolic-ref", "--short", "HEAD"]),
        "main"
    );
    assert_eq!(world.git(&repo, &["rev-parse", "HEAD"]), before);
    assert_eq!(world.git(&repo, &["status", "--short"]), "");
}

#[test]
fn a_run_stopped_while_commits_move_leaves_the_branch_and_names_the_way_back() {
    let world = plain_macs("stopped-there", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    goes_back_as_told(&world, "Desk", 1);
    go_along(&world, "Old", "Desk");
}

fn left_without_a_branch(name: &str) -> World {
    let world = plain_macs(name, OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    stopped_while_signing(&world, "Desk", 1);
    world.git(REPO, &["rebase", "--abort"]);
    world
}

fn goes_every_told_way(world: &World, said: &str) {
    let ways: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    for way in &ways {
        let args: Vec<&str> = way.split(' ').skip(1).collect();
        if way.starts_with("git ") {
            world.git("", &args);
        } else {
            world.heimr("Desk", &[&args[..], &["--no-status"]].concat());
        }
    }
    let branch = world.git(REPO, &["symbolic-ref", "--short", "HEAD"]);
    assert_eq!(branch, "main", "{ways:?}");
    assert_eq!(world.git(REPO, &["stash", "list"]), "", "{ways:?}");
}

#[test]
fn an_edit_made_while_the_move_stands_open_is_kept_on_the_way_back() {
    for group in ["machine", "profile"] {
        let world = plain_macs(&format!("edit-open-{group}"), OFFICE, &["Boss", "Desk"]);
        if group == "machine" {
            private_of_desk(&world);
            renamed(&world, &[("Desk", "Old")]);
            world.works("Boss", &["commit", "--push"]);
        } else {
            for_office(&world, "Desk");
            world.works("Desk", &["commit"]);
            let rename = ["profile", "rename", "office", "work", "--yes"];
            world.works("Boss", &rename);
            world.works("Boss", &["commit", "--push"]);
        }
        stopped_while_signing(&world, "Desk", 1);
        let config = format!("{}\n[appearance]\ndark = true\n", world.config("Desk"));
        world.put(&format!("{REPO}/heimr.toml"), &config);
        let said = stopped(&world, "Desk", &["sync"]);
        assert!(said.contains("heimr.toml was changed since"), "{said}");
        goes_every_told_way(&world, &said);
        assert!(world.config("Desk").contains("dark = true"), "{group}");
        let changed = world.git(REPO, &["diff", "--name-only"]);
        assert_eq!(changed, "heimr.toml", "{group}");
        assert_eq!(world.git(REPO, &["diff", "--cached", "--name-only"]), "");
    }
}

#[test]
fn a_rename_during_a_stopped_move_names_the_way_back_and_not_the_rebase() {
    let world = plain_macs("follow-open", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    stopped_while_signing(&world, "Desk", 1);
    let said = stopped(&world, "Desk", &FOLLOW);
    assert!(said.contains("main still has them as they were"), "{said}");
    assert!(!said.contains("--continue"), "{said}");
    goes_every_told_way(&world, &said);
    world.works("Desk", &FOLLOW);
    world.works("Desk", &["commit", "--push"]);
}

#[test]
fn a_mark_that_an_older_stop_left_does_not_count_once_a_branch_is_back() {
    let world = left_without_a_branch("old-mark");
    world.git(REPO, &["switch", "--quiet", "main"]);
    world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
    world.heimr("Desk", &["sync", "--no-status"]);
    world.works("Desk", &FOLLOW);
    world.git(REPO, &["checkout", "--quiet", "--detach"]);
    world.works("Desk", &["set", "appearance", "dark", "true"]);
    world.works("Desk", &["commit"]);
}

#[test]
fn a_commit_without_the_branch_that_heimr_left_is_refused() {
    let world = left_without_a_branch("no-branch");
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Desk", &["commit"]);
    assert!(said.contains("switch main` returns to main"), "{said}");
    assert!(!said.contains("stash"), "{said}");
    world.works("Desk", &["set", "appearance", "dark", "true"]);
    let said = stopped(&world, "Desk", &["commit"]);
    let told = said.find("heimr.toml was changed since").unwrap();
    let kept = said.find("stash push`").unwrap();
    let left = said.find("switch --discard-changes main`").unwrap();
    assert!(told < kept && kept < left, "{said}");
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
    let ways = said.split('`').skip(1).step_by(2);
    for way in ways {
        let words: Vec<&str> = way.split(' ').skip(1).collect();
        match way.starts_with("git ") {
            true => drop(world.git("", &words)),
            false => drop(world.heimr("Desk", &[&words[..], &["--no-status"]].concat())),
        }
    }
    assert!(world.config("Desk").contains("dark = true"));
    assert!(world.config("Desk").contains("[machine.Old]"));
    assert_eq!(world.git(REPO, &["status", "--short"]), "M heimr.toml");
}

#[test]
fn a_run_stopped_on_the_mac_with_the_rename_can_go_back_too() {
    for at in [1, 2] {
        let world = plain_macs("stopped-here", OFFICE, &["Boss", "Desk"]);
        private_of_desk(&world);
        world.works("Desk", &["commit", "--push"]);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        goes_back_as_told(&world, "Boss", at);
        world.works("Boss", &["commit", "--push"]);
        assert_eq!(held_by(&world, "Boss", "Old"), (true, true));
        assert!(!world.config("Boss").contains("[machine.Desk]"));
    }
}

#[test]
fn a_new_dotfile_left_under_a_name_of_another_mac_stops_the_follow() {
    let world = three("file-pulled");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    own_file(&world);
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &FOLLOW);
    let told = "[machine.Desk] is for another Mac now, and uncommitted changes are in files/machines/Desk/.newrc, so nothing was changed";
    assert!(said.contains(told), "{said}");
    assert!(said.contains("to files/machines/Old and revert"), "{said}");
    let place = |name: &str| {
        world
            .dir
            .join(format!("{REPO}/files/machines/{name}/.newrc"))
    };
    std::fs::rename(place("Desk"), place("Old")).unwrap();
    world.works("Desk", &FOLLOW);
    world.works("Desk", &["commit", "--push"]);
    pushed_as(&world, "Old");
}

impl World {
    fn last_report(&self, mac: &str) -> PathBuf {
        let folder = self.dir.join(mac).join("Library/Logs/heimr");
        let mut found = std::fs::read_dir(folder).unwrap().flatten();
        let file = found.find(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            name.starts_with("report-") && name.ends_with(".json")
        });
        file.unwrap().path()
    }

    fn failing_since(&self, mac: &str, hours: u64) {
        let path = self.last_report(mac);
        let mut report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let at = report["at"].as_u64().unwrap();
        report["unfetched_since"] = (at - hours * 3600).into();
        std::fs::write(&path, serde_json::to_vec(&report).unwrap()).unwrap();
    }
}

#[test]
fn a_mac_whose_fetches_keep_failing_is_named_once_a_report_would_be_stale() {
    let world = two_controlled("unfetched");
    let lock = world.dir.join(REPO).join(".git/refs/heimr/upstream.lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, "").unwrap();
    world.git(
        "seed",
        &["commit", "--quiet", "--allow-empty", "-m", "next"],
    );
    world.git("seed", &["push", "--quiet"]);
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["fleet", "status"]);
    let said = world.works("Desk", &["agent", "status"]);
    assert!(said.contains("without new commits"), "{said}");
    world.failing_since("Desk", 11);
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["fleet", "status"]);
    world.failing_since("Desk", 13);
    assert_eq!(world.agent_runs("Desk").0, 0);
    for args in [&["fleet", "status"][..], &["fleet", "status", "--json"]] {
        let (code, said) = world.heimr("Boss", args);
        let said = words(&said);
        assert_eq!(code, 1, "{said}");
        for part in [
            "Desk receives no new commits, because its fetches have failed since 20",
            "upstream.lock",
            "if no Git runs on that Mac, delete that lock file",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
    }
    let said = world.works("Desk", &["agent", "status"]);
    assert!(
        said.contains("if no Git runs on this Mac, delete that lock file"),
        "{said}"
    );
    assert!(said.contains("but no new commits arrive"), "{said}");
    std::fs::remove_file(&lock).unwrap();
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["fleet", "status"]);
}

#[test]
fn macs_that_are_stuck_for_different_reasons_are_counted_in_one_sentence() {
    let world = World::new("mixed", &trio(), &["Boss", "Desk", "Mini"]);
    world.controlled();
    world.works("Mini", &["agent", "install"]);
    let public = world.at("control.pub");
    let allow = ["remote", "allow", "--mode", "read", "--key", &public];
    let (code, said) = world.in_a_terminal("Mini", &allow, "y\n");
    assert_eq!(code, 0, "{said}");
    let mini = "Mini/.config/heimr/repo";
    world.git(mini, &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    world.agent_runs("Mini");
    let shown = world.works("Mini", &["remote", "status"]);
    let print = shown.split("signed with SHA256:").nth(1).unwrap();
    let print = format!("SHA256:{}", print.split(' ').next().unwrap());
    world.works("Boss", &["fleet", "trust", "Mini", &print]);
    world.git(
        "seed",
        &["commit", "--quiet", "--allow-empty", "-m", "next"],
    );
    world.git("seed", &["push", "--quiet"]);
    let lock = world.dir.join(REPO).join(".git/refs/heimr/upstream.lock");
    std::fs::create_dir_all(lock.parent().unwrap()).unwrap();
    std::fs::write(&lock, "").unwrap();
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.failing_since("Desk", 13);
    assert_eq!(world.agent_runs("Desk").0, 0);
    let (code, said) = world.heimr("Boss", &["fleet", "status"]);
    let said = words(&said);
    assert_eq!(code, 1, "{said}");
    for part in [
        "Desk receives no new commits",
        "Mini works with other commits than the repository",
        "2 machines work with other commits than the repository or receive no new ones.",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
}

fn base_with_foo(world: &World) {
    let base = "[apps.Foo]\ndomain = \"dev.t\"\n\n[apps.Foo.values]\nk = 5\n";
    let copy = heimr::base::stamped(&"a".repeat(40), base);
    world.put(&format!("{BOSS}/base.toml"), &copy);
    world.git(BOSS, &["add", "base.toml"]);
    world.git(BOSS, &["commit", "--quiet", "-m", "base"]);
    world.git(BOSS, &["push", "--quiet"]);
    world.works("Desk", &["sync", "--no-status"]);
}

#[test]
fn a_reset_of_a_renamed_mac_and_a_value_set_there_never_meet() {
    let config = format!("{OFFICE}\n{MANAGE}")
        .lines()
        .fold(String::new(), |all, line| {
            match ["apps = false", "appearance = false", "defaults = false"].contains(&line) {
                true => all,
                false => all + line + "\n",
            }
        });
    let accent = ["NSGlobalDomain", "AppleAccentColor"];
    for (case, set, reset, path) in [
        (
            "accent",
            vec!["appearance", "accent", "blue"],
            accent,
            "machine.Old.appearance.accent",
        ),
        (
            "app",
            vec!["dev.t", "k", "7", "--app", "Foo"],
            ["dev.t", "k"],
            "machine.Old.apps.Foo.values.k",
        ),
    ] {
        let world = World::new(&format!("reset-{case}"), &config, &["Boss", "Desk"]);
        base_with_foo(&world);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        world.works(
            "Boss",
            &[&["set"], &set[..], &["--to", "machine:Old"]].concat(),
        );
        world.works("Boss", &["commit", "--push"]);
        world.works(
            "Desk",
            &[&["reset"], &reset[..], &["--to", "here"]].concat(),
        );
        world.works("Desk", &["commit"]);
        let (tip, own) = (
            world.git(REPO, &["rev-parse", "HEAD"]),
            world.config("Desk"),
        );
        let said = stopped(&world, "Desk", &["sync", "--no-status"]);
        assert!(said.contains(path), "{said}");
        assert!(said.contains("this Mac's commit resets it"), "{said}");
        let told = "[machine.Desk] was renamed to [machine.Old] on origin/main";
        assert!(said.contains(told), "{said}");
        assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), tip);
        assert_eq!(world.config("Desk"), own);
        assert_eq!(world.git(REPO, &["status", "--short"]), "");
    }
}

fn everyone_signs(world: &World) {
    let allowed = format!("test@example.invalid {}", key(world, "allowed"));
    world.put("signers", &allowed);
    let config = world
        .read("gitconfig")
        .replace("gpgsign = false", "gpgsign = true");
    let signs = format!(
        "[gpg]\n\tformat = ssh\n[gpg \"ssh\"]\n\tallowedSignersFile = {}\n[user]\n\tsigningkey = {}\n",
        world.at("signers"),
        world.at("allowed.pub")
    );
    world.put("gitconfig", &format!("{config}{signs}"));
    world.git(
        BOSS,
        &["commit", "--quiet", "--allow-empty", "-m", "signed"],
    );
    world.git(BOSS, &["push", "--quiet"]);
    for mac in ["Desk", "Mini"] {
        let repo = format!("{mac}/.config/heimr/repo");
        world.git(&repo, &["pull", "--quiet"]);
    }
    let signed = ["--require-signed", "--signers", &world.at("signers")].map(String::from);
    let signed: Vec<&str> = signed.iter().map(String::as_str).collect();
    world.works("Mini", &[&ALLOW[..], &signed].concat());
}

#[test]
fn commits_that_move_to_a_new_name_are_signed_again() {
    for (first, second) in [("Boss", "Desk"), ("Desk", "Boss")] {
        let world = three(&format!("signed-{first}"));
        everyone_signs(&world);
        let start = world.git(BOSS, &["rev-parse", "HEAD"]);
        renamed(&world, &[("Desk", "Old")]);
        edited(&world, "Desk", "me@Desk", "you@Desk");
        world.works("Desk", &["commit"]);
        own_file(&world);
        world.works(first, &["commit", "--push"]);
        let said = world.works(second, &["commit", "--push"]);
        let told = "[machine.Desk] was renamed to [machine.Old]";
        assert!(said.contains(told), "{said}");
        let range = format!("{start}..main");
        let listed = world.git("origin.git", &["log", "--format=%G? %s", &range]);
        assert!(listed.lines().count() > 1, "{listed}");
        assert!(listed.lines().all(|l| l.starts_with("G ")), "{listed}");
        pushed_as(&world, "Old");
        let (code, said) = world.agent_runs("Mini");
        assert_eq!(code, 0, "{said}");
        let mini = "Mini/.config/heimr/repo";
        let now = world.git("origin.git", &["rev-parse", "main"]);
        assert_eq!(world.git(mini, &["rev-parse", "HEAD"]), now, "{said}");
    }
}

const HOST_SSH: &str = "#!/bin/bash
here=$(cd \"$(dirname \"$0\")/..\" && pwd -P)
[ \"$1\" = -G ] && { echo hostname github.com; exit 0; }
case \"$*\" in *git@github.com*) ;; *) exit 255;; esac
if [ -e \"$here/away\" ]; then
  echo 'ssh: connect to host github.com port 22: Connection refused' >&2
  exit 255
fi
if [ \"${HOME##*/}\" = Desk ] && [ ! -e \"$here/listed\" ]; then
  echo 'git@github.com: Permission denied (publickey).' >&2
  exit 255
fi
for last in \"$@\"; do :; done
cd \"$here\" && eval \"$last\"
";

const HOST_GH: &str = "#!/bin/bash
here=$(cd \"$(dirname \"$0\")/..\" && pwd -P)
case \"$*\" in
  'auth status'*) ;;
  'repo deploy-key list'*) [ -e \"$here/listed\" ] && cat \"$here/listed\" || echo '[]';;
  'repo deploy-key delete 12'*) rm \"$here/listed\";;
  *) exit 1;;
esac
";

impl World {
    fn with_a_deploy_key(&self) {
        self.put("bin/ssh", HOST_SSH);
        self.put("bin/gh", HOST_GH);
        let gh = self.dir.join("bin/gh");
        std::fs::set_permissions(gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        let public = self.read("control.pub");
        let blob = public.rsplit_once(' ').unwrap().0;
        let listed = serde_json::json!([{"id": 12, "title": "heimr agent Desk", "key": blob}]);
        self.put("listed", &listed.to_string());
        std::fs::create_dir_all(self.dir.join("me")).unwrap();
        std::os::unix::fs::symlink(self.at("origin.git"), self.dir.join("me/cfg.git")).unwrap();
        for mac in ["Boss", "Desk"] {
            let repo = format!("{mac}/.config/heimr/repo");
            let url = "git@github.com:me/cfg.git";
            self.git(&repo, &["remote", "set-url", "origin", url]);
        }
        let mut notes: serde_json::Value = serde_json::from_str(&self.fleet_notes()).unwrap();
        notes["deploy_keys"] = serde_json::json!({"Desk": format!("{blob} heimr agent Desk")});
        self.put(&self.fleet_file(), &notes.to_string());
    }

    fn boss_has_no_files_of(&self, mac: &str) {
        let folder = format!("Boss/.config/heimr/repo/files/machines/{mac}");
        std::fs::remove_dir_all(self.dir.join(folder)).unwrap();
    }

    fn is_let_in(&self) -> bool {
        self.dir.join("listed").exists()
    }
}

#[test]
fn a_mac_that_goes_on_under_a_new_computer_name_keeps_its_deploy_key() {
    let world = two_controlled("goes-on");
    world.with_a_deploy_key();
    world.put("Desk/name", "Pult 2");
    world.works("Desk", &["capture", "--to", "here", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    world.boss_has_no_files_of("Desk");

    let said = world.works("Boss", &["fleet", "remove", "Desk", "--yes"]);
    assert!(world.is_let_in(), "{said}");
    let stays = "deploy key remains, because the same Mac also reports as Pult 2 and uses it";
    assert!(said.contains(stays), "{said}");
    assert!(!said.contains("heimr uninstall"), "{said}");
    assert!(!said.contains("heimr remote off"), "{said}");
    world.works("Boss", &["commit", "--push"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    assert!(!said.contains("Permission denied"), "{said}");

    let said = world.works("Boss", &["fleet", "remove", "Pult 2", "--yes"]);
    assert!(said.contains("is deleted from the Git host"), "{said}");
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_mac_renamed_there_first_keeps_its_deploy_key_when_the_old_name_goes() {
    let world = two_controlled("there-key");
    world.with_a_deploy_key();
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Studio");
    let said = world.works("Boss", &["fleet", "remove", "Desk", "--yes"]);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("also reports as Studio"), "{said}");
    assert!(!said.contains("heimr uninstall"), "{said}");
}

#[test]
fn a_deploy_key_goes_although_the_mac_still_reports_under_its_earlier_name() {
    let world = two_controlled("earlier-key");
    world.with_a_deploy_key();
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.boss_has_no_files_of("Studio");
    world.works("Boss", &["commit"]);
    let said = world.works("Boss", &["fleet", "remove", "Studio", "--yes"]);
    assert!(said.contains("is deleted from the Git host"), "{said}");
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_deploy_key_stays_while_the_reports_cannot_be_read() {
    let world = two_controlled("unread-key");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    world.put("away", "");
    let remove = ["fleet", "remove", "Desk", "--yes"];
    let (code, said) = world.heimr("Boss", &remove);
    let said = words(&said);
    assert_eq!(code, 1, "{said}");
    assert!(world.is_let_in(), "{said}");
    let stays = "remains for now, because heimr cannot determine whether that Mac uses it under another name: git ls-remote origin failed: ssh: connect to host github.com port 22: Connection refused";
    assert!(said.contains(stays), "{said}");
    std::fs::remove_file(world.dir.join("away")).unwrap();
    world.works("Boss", &remove);
    assert!(!world.is_let_in());
}

impl World {
    fn key_named(&self, name: &str) -> String {
        let path = self.at(name);
        let made = self
            .command("", "ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f", &path])
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", text(&made));
        self.read(&format!("{name}.pub")).trim().to_string()
    }

    fn pushes_report(&self, branch: &str, name: &str, body: &str, key: Option<&str>) {
        let work = format!("pushes-{}", branch.replace('%', "_"));
        self.git("", &["init", "--quiet", &work]);
        let report = format!("{work}/reports/{name}.json");
        self.put(&report, body);
        if let Some(key) = key {
            let mut sign = self.command("", "ssh-keygen");
            sign.args(["-q", "-Y", "sign", "-n", "heimr-report", "-f"]);
            let out = sign.args([self.at(key), self.at(&report)]).output();
            let out = out.unwrap();
            assert!(out.status.success(), "{}", text(&out));
        }
        self.git(&work, &["add", "."]);
        self.git(&work, &["commit", "--quiet", "-m", "report"]);
        let to = format!("HEAD:refs/heads/heimr/reports/{branch}");
        let origin = self.at("origin.git");
        self.git(&work, &["push", "--quiet", "--force", &origin, &to]);
    }

    fn trusts_it_as(&self, name: &str) {
        let shown = self.works("Desk", &["remote", "status"]);
        let print = shown.split("signed with SHA256:").nth(1).unwrap();
        let print = format!("SHA256:{}", print.split(' ').next().unwrap());
        self.works("Boss", &["fleet", "trust", name, &print]);
    }

    fn goes_on_as(&self, name: &str) {
        self.put("Desk/name", name);
        self.works("Desk", &["capture", "--to", "here", "--yes"]);
        self.works("Desk", &["commit", "--push"]);
        std::thread::sleep(Duration::from_millis(1100));
        let (code, said) = self.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        self.boss_has_no_files_of("Desk");
    }

    fn is_silent_as_desk(&self) {
        self.last_spoke("Desk", "Desk", 50);
    }

    fn last_spoke(&self, branch: &str, name: &str, at: u64) {
        let shown = "heimr/reports/Desk:reports/Desk.json";
        let report = self.git("origin.git", &["show", shown]);
        let mut report: serde_json::Value = serde_json::from_str(&report).unwrap();
        report["at"] = at.into();
        report["machine"] = name.into();
        let folder = "Desk/Library/Application Support/heimr";
        let mut kept = std::fs::read_dir(self.dir.join(folder)).unwrap().flatten();
        let key = kept.find_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            (name.starts_with("remote-key") && !name.ends_with(".pub")).then_some(name)
        });
        let key = format!("{folder}/{}", key.unwrap());
        self.pushes_report(branch, name, &report.to_string(), Some(&key));
        if name != "Desk" {
            return;
        }
        let mut notes: serde_json::Value = serde_json::from_str(&self.fleet_notes()).unwrap();
        notes["seen"]["Desk"] = at.into();
        self.put(&self.fleet_file(), &notes.to_string());
    }

    fn removes(&self, names: &[&str], expected: i32) -> String {
        let args = [&["fleet", "remove"][..], names, &["--yes"]].concat();
        let (code, said) = self.heimr("Boss", &args);
        assert_eq!(code, expected, "{said}");
        words(&said)
    }

    fn notes_the_key_as(&self, name: &str) {
        let mut notes: serde_json::Value = serde_json::from_str(&self.fleet_notes()).unwrap();
        let line = notes["deploy_keys"]["Desk"].clone();
        notes["deploy_keys"] = serde_json::json!({ name: line });
        self.put(&self.fleet_file(), &notes.to_string());
    }
}

fn said_by(name: &str, key: &str) -> String {
    serde_json::json!({"machine": name, "key": key, "at": 9_999_999_999u64}).to_string()
}

const STAYS: &str = "deploy key remains, because";

#[test]
fn a_report_from_a_stranger_does_not_keep_a_deploy_key() {
    let world = two_controlled("stranger-key");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    let key = world.key_named("stranger");
    for name in ["Desk", "x", "y"] {
        world.pushes_report(name, name, &said_by(name, &key), Some("stranger"));
    }
    world.pushes_report("zz", "zz", &"a".repeat(6_000_000), None);
    let said = world.removes(&["Desk"], 0);
    assert!(said.contains("is deleted from the Git host"), "{said}");
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_deploy_key_stays_when_the_report_under_the_trusted_new_name_is_gone_or_spoiled() {
    for (case, spoiled) in [("gone", false), ("spoiled", true)] {
        let world = two_controlled(&format!("new-report-{case}"));
        world.with_a_deploy_key();
        world.goes_on_as("Pult 2");
        world.works("Boss", &["sync"]);
        world.trusts_it_as("Pult 2");
        if spoiled {
            world.pushes_report("Pult%202", "Pult 2", "{}", None);
        } else {
            let branch = "refs/heads/heimr/reports/Pult%202";
            world.git("origin.git", &["update-ref", "-d", branch]);
        }
        let said = world.removes(&["Desk"], 0);
        assert!(world.is_let_in(), "{said}");
        let why = format!("{STAYS} Pult 2 is the same Mac, and no report shows whether it still has that name and uses the key");
        assert!(said.contains(&why), "{said}");
        let both = "`heimr fleet remove Desk 'Pult 2'` removes both names together";
        assert!(said.contains(both), "{said}");
    }
}

#[test]
fn removing_a_mac_that_goes_on_under_an_unknown_name_is_no_success() {
    let world = two_controlled("unknown-name");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    for sync in [
        "nothing was changed heimr sync heimr fleet trust 'Pult 2' SHA256:",
        "nothing was changed heimr fleet trust 'Pult 2' SHA256:",
    ] {
        let said = world.removes(&["Desk"], 1);
        assert!(world.is_let_in(), "{said}");
        for part in [
            "heimr cannot determine whether Desk continues under another name",
            "also came in as Pult 2, and no record on this Mac shows",
            "heimr fleet remove Desk 'Pult 2'",
            sync,
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(world.branches().contains("heimr/reports/Desk"));
        world.works("Boss", &["sync"]);
    }
    world.trusts_it_as("Pult 2");
    let said = world.removes(&["Desk"], 0);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains(STAYS), "{said}");
    world.removes(&["Pult 2"], 0);
    assert!(!world.is_let_in());
}

#[test]
fn a_report_under_the_new_name_in_another_case_hides_nothing() {
    let world = two_controlled("other-case");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    world.pushes_report("other", "x", "{}", None);
    world.git("origin.git", &["pack-refs", "--all"]);
    let packed = world.read("origin.git/packed-refs");
    let packed = packed.replace("heimr/reports/other", "heimr/reports/pULT%202");
    world.put("origin.git/packed-refs", &packed);
    let said = world.removes(&["Desk"], 0);
    assert!(world.is_let_in(), "{said}");
    assert!(
        said.contains("the same Mac also reports as Pult 2"),
        "{said}"
    );
}

#[test]
fn a_deploy_key_the_git_host_no_longer_has_counts_as_gone() {
    let world = two_controlled("gone-by-hand");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    std::fs::remove_file(world.dir.join("listed")).unwrap();
    let said = world.removes(&["Desk"], 0);
    assert!(!said.contains("deploy key remains"), "{said}");
}

#[test]
fn both_names_of_a_mac_go_together_with_one_deploy_key() {
    for (case, known, names) in [
        ("old", "trusted", ["Desk", "Pult 2"]),
        ("new", "trusted", ["Pult 2", "Desk"]),
        ("section", "synced", ["Pult 2", "Desk"]),
        ("unknown", "", ["Desk", "Pult 2"]),
    ] {
        let world = two_controlled(&format!("both-{case}"));
        world.with_a_deploy_key();
        world.goes_on_as("Pult 2");
        if !known.is_empty() {
            world.works("Boss", &["sync"]);
        }
        if known == "trusted" {
            world.trusts_it_as("Pult 2");
        }
        let said = world.removes(&names, 0);
        assert!(!world.is_let_in(), "{said}");
        assert_eq!(
            said.matches("is deleted from the Git host").count(),
            1,
            "{said}"
        );
        let same = said.contains("is the same one as for Desk");
        assert_eq!(same, known == "trusted", "{said}");
        let asked = said.contains("if Pult 2 is another Mac than Desk, delete its deploy key");
        assert_eq!(asked, known == "synced", "{said}");
        assert!(!said.contains("delete the deploy key"), "{said}");
    }
}

#[test]
fn an_earlier_name_that_was_left_over_does_not_keep_the_deploy_key() {
    let world = two_controlled("left-over");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    world.works("Boss", &["fleet", "status"]);
    world.notes_the_key_as("Pult 2");
    world.is_silent_as_desk();
    let said = world.removes(&["Pult 2"], 0);
    assert!(!world.is_let_in(), "{said}");
    let left = "the same Mac was Desk before, and that name is still there; `heimr fleet remove Desk` ends it too";
    assert!(said.contains(left), "{said}");
    let said = world.removes(&["Desk"], 0);
    assert!(!said.contains("delete the deploy key"), "{said}");
}

#[test]
fn a_deploy_key_stays_until_the_other_name_of_its_mac_is_silent() {
    let world = two_controlled("two-with-one");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    for _ in 0..2 {
        let said = world.removes(&["Pult 2"], 1);
        assert!(world.is_let_in(), "{said}");
        assert!(said.contains("two Macs seem to share one key"), "{said}");
        assert!(said.contains("Something of Pult 2 is left."), "{said}");
    }
    world.is_silent_as_desk();
    let said = world.removes(&["Pult 2"], 0);
    assert!(!world.is_let_in(), "{said}");
}

impl World {
    fn desk_says(&self, branch: &str, name: &str, at: u64) {
        let folder = "Desk/Library/Application Support/heimr";
        let mut kept = std::fs::read_dir(self.dir.join(folder)).unwrap().flatten();
        let key = kept.find_map(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            (name.starts_with("remote-key") && !name.ends_with(".pub")).then_some(name)
        });
        let key = format!("{folder}/{}", key.unwrap());
        let public = self.read(&format!("{key}.pub")).trim().to_string();
        let body = serde_json::json!({"machine": name, "key": public, "at": at});
        self.pushes_report(branch, name, &body.to_string(), Some(&key));
    }

    fn trusts_mini_with_another_key(&self) {
        let mut notes: serde_json::Value = serde_json::from_str(&self.fleet_notes()).unwrap();
        notes["trusted"]["Mini"] = format!("SHA256:{}", "A".repeat(43)).into();
        self.put(&self.fleet_file(), &notes.to_string());
    }
}

const LATE: u64 = 9_999_999_999;

#[test]
fn a_removed_mac_cannot_keep_its_deploy_key_with_the_name_of_another_mac() {
    for name in ["Boss", "Mini"] {
        let world = two_controlled(&format!("borrowed-{name}"));
        world.with_a_deploy_key();
        world.boss_has_no_files_of("Desk");
        world.trusts_mini_with_another_key();
        world.desk_says(name, name, LATE);
        let said = world.removes(&["Desk"], 0);
        assert!(!world.is_let_in(), "{said}");
        assert!(!said.contains(name), "{said}");
        let notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
        assert_eq!(notes["deploy_keys"][name], serde_json::Value::Null);
    }
}

#[test]
fn a_renamed_mac_that_slept_for_days_keeps_its_deploy_key() {
    let world = two_controlled("slept");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    let hours_ago = |hours: u64| {
        let now = std::time::SystemTime::now();
        now.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() - hours * 3600
    };
    world.last_spoke("Desk", "Desk", hours_ago(100));
    world.last_spoke("Pult%202", "Pult 2", hours_ago(60));
    let said = world.removes(&["Desk"], 1);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("also came in as Pult 2"), "{said}");
    world.removes(&["Desk", "--delete-key"], 0);
    assert!(!world.is_let_in());
}

#[test]
fn a_deploy_key_that_stays_without_gh_is_no_success_even_with_quiet() {
    let world = two_controlled("no-gh");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    let gh = world.dir.join("bin/gh");
    std::fs::rename(&gh, world.dir.join("gh")).unwrap();
    let quiet = ["-q", "fleet", "remove", "Desk", "--yes"];
    for _ in 0..2 {
        let (code, said) = world.heimr("Boss", &quiet);
        let said = words(&said);
        assert_eq!(code, 1, "{said}");
        for part in [
            "Desk can read and write the repository until that key has been deleted, and heimr keeps its note of the key",
            "delete the deploy key of Desk at https://github.com/",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert!(world.fleet_notes().contains("\"deploy_keys\""));
    }
    std::fs::rename(world.dir.join("gh"), &gh).unwrap();
    let (code, said) = world.heimr("Boss", &quiet);
    assert_eq!(code, 0, "{said}");
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_key_deleted_by_hand_without_gh_ends_the_control_on_your_word() {
    let world = two_controlled("told-gone");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    let both = ["fleet", "remove", "Desk", "--key-deleted", "--delete-key"];
    let (code, said) = world.heimr("Boss", &both);
    assert_eq!(code, 2, "{said}");
    let said = world.removes(&["Desk", "--key-deleted"], 1);
    assert!(said.contains("the Git host still lists it"), "{said}");
    assert!(world.is_let_in(), "{said}");
    let gh = world.dir.join("bin/gh");
    std::fs::rename(&gh, world.dir.join("gh")).unwrap();
    let plain = ["fleet", "remove", "Desk"];
    let (code, said) = world.in_a_terminal("Boss", &plain, "y\nn\n");
    assert_eq!(code, 1, "{said}");
    let said = words(&said);
    assert!(
        said.contains("Is the deploy key of Desk deleted at https://github.com/"),
        "{said}"
    );
    assert!(
        said.contains("heimr fleet remove Desk --key-deleted"),
        "{said}"
    );
    let said = world.removes(&["Desk", "--key-deleted"], 0);
    assert!(
        said.contains("counts as deleted, because the user confirmed it"),
        "{said}"
    );
    assert!(!world.fleet_notes().contains("heimr agent Desk"));
}

#[test]
fn a_section_alone_does_not_make_two_names_one_mac() {
    let world = two_controlled("only-section");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    world.desk_says("Mini", "Mini", LATE);
    let said = world.removes(&["Desk"], 1);
    assert!(said.contains("also came in as Mini"), "{said}");
    assert!(world.is_let_in(), "{said}");
    assert!(world.branches().contains("heimr/reports/Desk"));
    assert!(world.config("Boss").contains("[machine.Desk]"));
}

#[test]
fn a_report_dated_ahead_does_not_cost_a_renamed_mac_its_deploy_key() {
    let world = two_controlled("ran-ahead");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    world.desk_says("Desk", "Desk", LATE);
    let said = world.removes(&["Desk"], 1);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("ahead of the clock of this Mac"), "{said}");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
}

#[test]
fn a_pushed_section_whose_name_reads_as_an_option_is_not_taken() {
    let world = two_controlled("dash-section");
    let before = world.config("Boss");
    let section = "\n[machine.\"--web=https://git.evil.example\"]\n";
    let theirs = format!("{}{section}", world.config("Desk"));
    world.put("Desk/.config/heimr/repo/heimr.toml", &theirs);
    let repo = "Desk/.config/heimr/repo";
    world.git(repo, &["commit", "--quiet", "-am", "names"]);
    world.git(repo, &["push", "--quiet"]);
    let (code, said) = world.heimr("Boss", &["sync"]);
    assert_eq!(code, 1, "{said}");
    let why = "every command reads a name that starts with - as an option";
    assert!(words(&said).contains(why), "{said}");
    assert_eq!(world.config("Boss"), before);
}

#[test]
fn a_removed_mac_loses_its_key_whatever_names_it_makes_up() {
    let world = two_controlled("new-names");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    let mut names = vec!["Desk"];
    for next in ["x1", "x2"] {
        world.desk_says(next, next, LATE);
        let said = world.removes(&names, 1);
        assert!(world.is_let_in(), "{said}");
        names.push(next);
    }
    world.desk_says("x3", "x3", LATE);
    let said = world.removes(&["Desk", "--delete-key"], 0);
    assert!(!world.is_let_in(), "{said}");
    assert!(!world.branches().contains("heimr/reports/Desk"));
}

#[test]
fn a_report_does_not_lead_to_the_deploy_key_of_another_mac() {
    let world = two_controlled("innocent");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    world.notes_the_key_as("Mini");
    world.trusts_mini_with_another_key();
    world.desk_says("Mini", "Mini", 1);
    let said = world.removes(&["Desk"], 0);
    assert!(world.is_let_in(), "{said}");
    let notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    assert!(notes["deploy_keys"]["Mini"].is_string(), "{notes}");
}

#[test]
fn a_deploy_key_without_a_note_is_asked_for_although_both_names_go() {
    let world = two_controlled("both-unnoted");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    let mut notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    notes["deploy_keys"] = serde_json::json!({});
    world.put(&world.fleet_file(), &notes.to_string());
    let said = world.removes(&["Desk", "Pult 2"], 0);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("delete the deploy key of Desk"), "{said}");
}

#[test]
fn a_deploy_key_noted_under_the_old_name_goes_with_the_new_one() {
    let world = two_controlled("old-note");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    world.is_silent_as_desk();
    let said = world.removes(&["Pult 2"], 0);
    assert!(!world.is_let_in(), "{said}");
    let key = "deploy key \"heimr agent Desk\", SHA256:";
    assert!(said.contains(key), "{said}");
    assert!(!said.contains("heimr did not note its key"), "{said}");
}

#[test]
fn a_report_names_the_mac_that_waits_for_its_name() {
    let world = three("held-there");
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    world.agent_runs("Desk");
    let last = std::fs::read_to_string(world.last_report("Desk")).unwrap();
    for part in [
        "heimr cannot determine which of the two is for the agent's Mac",
        "run `heimr machine rename Desk Old --follow` there if it is Old, or `heimr machine rename Desk Old --keep` if it is Desk",
    ] {
        assert!(last.contains(part), "{part}: {last}");
    }
    assert!(!last.contains("this Mac"), "{last}");
}

#[test]
fn a_new_dotfile_that_the_own_gitignore_hides_stops_a_rename_too() {
    let world = three("file-ruled");
    world.put(&format!("{BOSS}/.gitignore"), "*rc\n");
    world.git(BOSS, &["add", ".gitignore"]);
    world.git(BOSS, &["commit", "--quiet", "-m", "rule"]);
    world.git(BOSS, &["push", "--quiet"]);
    world.works("Desk", &["sync", "--no-status"]);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    own_file(&world);
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Desk", &["sync"]);
    let told = "[machine.Desk] was renamed to [machine.Old] there, and uncommitted changes are in files/machines/Desk/.newrc;";
    assert!(said.contains(told), "{said}");
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
    let said = stopped(&world, "Desk", &["commit"]);
    assert!(said.contains("the rule *rc in .gitignore"), "{said}");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &FOLLOW);
    assert!(
        said.contains("changes are in files/machines/Desk/.newrc, so nothing was changed"),
        "{said}"
    );
}

#[test]
fn a_hidden_file_in_the_folder_of_another_mac_does_not_stop_a_rename() {
    let own = "[machine.Boss]\nfiles.dir = \"dots\"\n";
    let config = OFFICE.replace("[machine.Boss]\n", own);
    let world = plain_macs("file-of-another", &config, &["Boss", "Desk"]);
    let hidden = "machines/Boss/.own.swp";
    world.put(&format!("{REPO}/.git/info/exclude"), "*.swp\n");
    world.put(&format!("{REPO}/{hidden}"), "editor\n");
    let said = world.works("Desk", &["commit"]);
    assert!(said.contains("Nothing to commit"), "{said}");
    renamed(&world, &[("Boss", "Chief")]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync", "--no-status"]);
    assert!(world.config("Desk").contains("[machine.Chief]"));
}

fn office_given_away(name: &str) -> World {
    let config = OFFICE.replace("\"me@desk\"\n", "\"me@desk\"\nprofiles = [\"office\"]\n");
    let world = plain_macs(name, &config, &["Boss", "Desk"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "add", "office"]);
    world.works("Boss", &["profile", "assign", "office", "Mini"]);
    world.works("Boss", &["commit", "--push"]);
    world
}

fn takes_the_ways(world: &World, said: &str) {
    let ways = said.split('`').skip(1).step_by(2);
    let ways: Vec<&str> = ways.filter(|way| way.starts_with("git ")).collect();
    assert_eq!(ways.len(), 2, "{said}");
    for way in ways {
        let run = world.command("Desk", "/bin/sh").args(["-c", way]).output();
        let run = run.unwrap();
        assert!(run.status.success(), "{way}: {}", text(&run));
    }
}

fn for_office(world: &World, mac: &str) {
    world.put(
        &format!("{mac}/.config/heimr/repo/files/profiles/office/.newrc"),
        "private\n",
    );
}

fn in_office(world: &World) -> bool {
    let files = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    files.contains("files/profiles/office/.newrc")
}

#[test]
fn a_file_left_under_the_old_name_of_a_profile_stops_a_commit() {
    let world = office_given_away("office-pulled");
    for_office(&world, "Desk");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    for args in [&["commit", "--push"][..], &["commit"]] {
        let said = stopped(&world, "Desk", args);
        for part in [
            "[profile.office] was renamed to [profile.work]",
            "files/profiles/office/.newrc",
            "files/profiles/work",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        assert_eq!(
            world.git(REPO, &["status", "--short"]),
            "?? files/profiles/"
        );
    }
    let place = |name: &str| world.dir.join(format!("{REPO}/files/profiles/{name}"));
    std::fs::create_dir_all(place("work")).unwrap();
    std::fs::rename(place("office").join(".newrc"), place("work").join(".newrc")).unwrap();
    world.works("Desk", &["commit"]);
    let files = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert!(files.contains("files/profiles/work/.newrc"), "{files}");
    assert!(!files.contains("office"), "{files}");
    for_office(&world, "Desk");
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

#[test]
fn a_file_for_the_new_profile_is_committed_as_told() {
    let world = office_given_away("office-meant");
    for_office(&world, "Desk");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &["commit"]);
    takes_the_ways(&world, &said);
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

#[test]
fn a_rename_that_comes_in_with_an_open_merge_stops_a_commit_too() {
    let world = office_given_away("office-merged");
    world.put(&format!("{BOSS}/files/profiles/office/.theirs"), "new\n");
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["commit", "--quiet", "--allow-empty", "-m", "own"]);
    for_office(&world, "Desk");
    let merge = ["pull", "--quiet", "--no-rebase", "--no-commit"];
    world.git(REPO, &merge);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    assert!(said.contains("files/profiles/office/.newrc"), "{said}");
    assert!(!said.contains(".theirs"), "{said}");
    takes_the_ways(&world, &said);
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

#[test]
fn a_file_added_after_the_rename_came_in_goes_to_the_new_profile() {
    let world = office_given_away("office-synced");
    world.works("Desk", &["sync", "--no-status"]);
    for_office(&world, "Desk");
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

fn adds_for_office(world: &World, mac: &str, file: &str) {
    world.put(&format!("{mac}/{file}"), "x\n");
    let add = ["files", "add", file, "--to", "profile:office"];
    world.works(mac, &add);
    world.works(mac, &["commit", "--push"]);
    let files = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    let place = format!("files/profiles/office/{file}");
    assert!(files.contains(&place), "{files}");
}

#[test]
fn a_file_added_for_the_new_profile_is_never_taken_for_an_old_one() {
    let world = office_given_away("office-fresh");
    let origin = world.at("origin.git");
    world.put("Mini/name", "Mini");
    let fresh = "Mini/.config/heimr/repo";
    world.git("", &["clone", "--quiet", &origin, fresh]);
    adds_for_office(&world, "Mini", ".newrc");
    adds_for_office(&world, "Mini", ".morerc");

    let world = office_given_away("office-second");
    for_office(&world, "Desk");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &["commit"]);
    takes_the_ways(&world, &said);
    adds_for_office(&world, "Desk", ".other");
}

#[test]
fn a_file_put_in_after_the_agent_took_a_rename_goes_to_the_new_profile() {
    let config = OFFICE.replace("\"me@desk\"\n", "\"me@desk\"\nprofiles = [\"office\"]\n");
    let world = plain_macs("office-agent", &config, &["Boss", "Desk"]);
    world.works("Desk", &["agent", "install"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "add", "office"]);
    world.works("Boss", &["commit", "--push"]);
    let (_, said) = world.agent_runs("Desk");
    assert!(world.config("Desk").contains("[profile.work]"), "{said}");
    for_office(&world, "Desk");
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

#[test]
fn a_file_under_a_name_that_only_a_renamed_profile_had_stops_a_commit() {
    let world = plain_macs("office-orphan", OFFICE, &["Boss", "Desk"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit", "--push"]);
    for_office(&world, "Desk");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &["commit", "--push"]);
    let told = "[profile.office] was renamed to [profile.work], and files/profiles/office/.newrc lies under the old name still, so nothing was committed";
    assert!(said.contains(told), "{said}");
    assert!(said.contains("to files/profiles/work"), "{said}");
    assert!(!said.contains("again, so"), "{said}");
    assert!(!in_office(&world));
}

#[test]
fn a_profile_that_finds_files_in_its_folder_says_so() {
    let world = plain_macs("office-finds", OFFICE, &["Boss", "Desk"]);
    world.put(&format!("{BOSS}/files/profiles/lab/.newrc"), "old\n");
    let told =
        "files/profiles/lab already holds 1 file, and every Mac with the profile lab receives them";
    let said = words(&world.works("Boss", &["profile", "add", "lab"]));
    assert!(said.contains(told), "{said}");
    let said = words(&world.works("Boss", &["profile", "assign", "lab", "Desk"]));
    assert!(said.contains(told), "{said}");
    let said = words(&world.works("Boss", &["profile", "assign", "lab", "Boss"]));
    assert!(!said.contains("already holds"), "{said}");
    let said = words(&world.works("Boss", &["profile", "add", "empty"]));
    assert!(!said.contains("already holds"), "{said}");
}

#[test]
fn a_file_of_another_mac_does_not_go_to_the_new_one_with_its_name() {
    let world = plain_macs("desk-of-boss", OFFICE, &["Boss", "Desk"]);
    let other = "Other/.config/heimr/repo";
    world.put("Other/name", "Mini");
    world.git("", &["clone", "--quiet", &world.at("origin.git"), other]);
    let private = format!("{BOSS}/files/machines/Desk/.secretrc");
    world.put(&private, "private for desk\n");
    let rename = ["machine", "rename", "Desk", "Old", "--yes"];
    world.works("Other", &rename);
    world.works("Other", &["commit"]);
    let add = ["machine", "add", "Desk", "--ssh", "me@new"];
    world.works("Other", &add);
    world.works("Other", &["commit", "--push"]);
    world.git(BOSS, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Boss", &["commit", "--push"]);
    for part in [
        "[machine.Desk] was renamed to [machine.Old], and there is a [machine.Desk] again",
        "files/machines/Desk/.secretrc",
        "to files/machines/Old",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let place = |name: &str| {
        world
            .dir
            .join(format!("{BOSS}/files/machines/{name}/.secretrc"))
    };
    std::fs::rename(place("Desk"), place("Old")).unwrap();
    world.works("Boss", &["commit", "--push"]);
    world.put(&private, "for the new one\n");
    world.works("Boss", &["commit", "--push"]);
}

#[test]
fn looking_after_files_of_other_macs_does_not_end_the_wait_of_the_renamed_one() {
    let world = plain_macs("desk-waits", OFFICE, &["Boss", "Desk"]);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    world.heimr("Desk", &["--machine", "Boss", "commit"]);
    world.heimr("Desk", &["commit"]);
    names_both(&sync_is_held(&world, "Desk"));
}

#[test]
fn a_hidden_file_that_commit_leaves_out_anyway_does_not_stop_it_after_a_rename() {
    let config = OFFICE.replace("[machine.Boss]\n", "[machine.Boss]\nfiles.dir = \"dots\"\n");
    let world = plain_macs("office-swap", &config, &["Boss", "Desk"]);
    world.put(&format!("{REPO}/.git/info/exclude"), "*.swp\n");
    world.put(&format!("{REPO}/profiles/office/.x.swp"), "editor\n");
    world.works("Desk", &["commit"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "add", "office"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync", "--no-status"]);
    world.works("Desk", &["commit"]);
}

#[test]
fn a_profile_that_was_removed_after_its_rename_is_not_named_as_the_way_out() {
    let world = plain_macs("office-gone", OFFICE, &["Boss", "Desk"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "remove", "work", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "add", "office"]);
    world.works("Boss", &["commit", "--push"]);
    for_office(&world, "Desk");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &["commit"]);
    let told = "[profile.office] was renamed to [profile.work], which was removed since, and there is a [profile.office] again";
    assert!(said.contains(told), "{said}");
    assert!(!said.contains("files/profiles/work"), "{said}");
    takes_the_ways(&world, &said);
    world.works("Desk", &["commit", "--push"]);
    assert!(in_office(&world));
}

#[test]
fn a_file_for_the_new_profile_goes_with_the_rename_made_here() {
    let world = plain_macs("office-here", OFFICE, &["Boss", "Desk"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "add", "office"]);
    for_office(&world, "Boss");
    world.works("Boss", &["commit", "--push"]);
    assert!(in_office(&world));
    let more = format!("{BOSS}/files/profiles/office/.more");
    world.put(&more, "more\n");
    world.works("Boss", &["commit", "--push"]);
}

fn state_file(world: &World, mac: &str) -> PathBuf {
    let folder = world
        .dir
        .join(format!("{mac}/Library/Application Support/heimr"));
    let files = std::fs::read_dir(folder).unwrap().flatten();
    let mut files = files.map(|file| file.path());
    let state = files.find(|path| {
        let name = path.file_name().unwrap().to_string_lossy();
        name.starts_with("state-") && name.ends_with(".json")
    });
    state.unwrap()
}

fn forgets(world: &World, mac: &str, gone: &[&str]) {
    let state = state_file(world, mac);
    let held = std::fs::read_to_string(&state).unwrap();
    let mut held: serde_json::Value = serde_json::from_str(&held).unwrap();
    for one in gone {
        held.as_object_mut().unwrap().remove(*one);
    }
    std::fs::write(&state, held.to_string()).unwrap();
}

fn forgets_whose_state_it_is(world: &World, mac: &str) {
    forgets(world, mac, &["machine", "named"]);
}

fn was_set_up_with_0_3_2(world: &World, mac: &str) {
    forgets(world, mac, &["named"]);
}

const GOES_ON_AS_DESK: &str = "[machine.Mini] was renamed to [machine.Desk], so heimr cannot determine whether that section is still for this Mac";

#[test]
fn a_mac_from_before_0_4_0_is_asked_once_when_another_one_gets_its_name() {
    for (by, at_once) in [("Boss", true), ("Boss", false), ("Mini", true)] {
        let world = three(&format!("replaced-{by}-{at_once}"));
        for mac in ["Desk", "Mini"] {
            was_set_up_with_0_3_2(&world, mac);
        }
        world.without_files_of(by, "Desk");
        world.works(by, &["machine", "remove", "Desk", "--yes"]);
        if !at_once {
            world.works(by, &["commit", "--push"]);
            world.works("Desk", &["sync", "--no-status"]);
            world.agent_runs("Desk");
        }
        world.works(by, &["machine", "rename", "Mini", "Desk", "--yes"]);
        world.works(by, &["commit", "--push"]);
        world.heimr("Desk", &["sync", "--no-status"]);
        world.agent_runs("Desk");
        let said = stopped(&world, "Desk", &APPLY);
        assert!(said.contains(GOES_ON_AS_DESK), "{by}: {said}");
        assert_eq!(value(&world, "Desk"), "1", "{by} {at_once}");
        let keep = "heimr machine rename Desk Mini --keep";
        assert!(said.contains(keep), "{by}: {said}");
        world.works("Desk", &["machine", "rename", "Desk", "Mini", "--keep"]);
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "2", "{by} {at_once}");
        let (_, said) = world.heimr("Boss", &["status"]);
        assert!(!said.contains("cannot determine"), "{said}");
    }
}

#[test]
fn a_mac_from_before_0_4_0_that_takes_part_in_no_rename_is_asked_nothing() {
    let world = three("no-part");
    for mac in ["Desk", "Mini"] {
        was_set_up_with_0_3_2(&world, mac);
    }
    world.works("Boss", &["machine", "rename", "Mini", "Lab", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync", "--no-status"]);
    world.works("Desk", &APPLY);
    let (_, said) = world.heimr("Desk", &["status"]);
    assert!(!said.contains("rename"), "{said}");
}

#[test]
fn a_mac_set_up_under_a_name_that_another_one_got_before_is_not_asked() {
    let world = three("set-up-after");
    std::fs::remove_file(state_file(&world, "Desk")).unwrap();
    world.without_files_of("Boss", "Desk");
    world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
    world.works("Boss", &["machine", "rename", "Mini", "Desk", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet"]);
    for _ in 0..2 {
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "2");
    }
    world.without_files_of("Boss", "Desk");
    world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
    world.works("Boss", &["machine", "rename", "Boss", "Desk", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.heimr("Desk", &["sync", "--no-status"]);
    let said = stopped(&world, "Desk", &APPLY);
    assert!(said.contains("[machine.Boss] was renamed to"), "{said}");
}

const AS_BEFORE: &str =
    "files/machines/Boss/.own\nfiles/machines/Desk/.own\nfiles/machines/Mini/.own";

fn notes_at_origin(world: &World) -> String {
    let list = ["ls-tree", "-r", "--name-only", "main", ".heimr", "files"];
    world.git("origin.git", &list)
}

#[test]
fn the_question_about_a_rename_names_the_files_left_under_the_new_name() {
    let world = three("half-back");
    renamed(&world, &[("Desk", "Old")]);
    let note = open_note(&world, "Boss");
    world.git(BOSS, &["restore", "heimr.toml"]);
    let before = world.git(BOSS, &["status", "--short"]);
    let said = stopped(&world, "Boss", &["commit"]);
    let told = String::from("if it was reverted, move what [machine.Desk] needs from files/machines/Old/.own to files/machines/Desk, run ");
    assert!(said.contains(&told), "{said}");
    assert_eq!(world.git(BOSS, &["status", "--short"]), before);
    let files = world.dir.join(BOSS).join("files/machines");
    std::fs::create_dir_all(files.join("Desk")).unwrap();
    std::fs::rename(files.join("Old/.own"), files.join("Desk/.own")).unwrap();
    takes_the_note_away_as_told(&world, &said);
    assert!(!world.dir.join(BOSS).join(&note).exists());
    world.heimr("Boss", &["commit", "--push"]);
    assert_eq!(notes_at_origin(&world), AS_BEFORE);
    assert_eq!(world.git(BOSS, &["status", "--short"]), "");
}

#[test]
fn a_changed_one_under_the_old_name_of_an_open_rename_stops_the_commit() {
    for (is_new, only_files) in [(true, false), (true, true), (false, false), (false, true)] {
        let world = three(&format!("new-or-back-{is_new}-{only_files}"));
        world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
        let note = world.git(BOSS, &["ls-files", "--others", "--cached", ".heimr"]);
        if is_new {
            edited(&world, "Boss", "[machine.Old]", "[machine.Desk]");
            typed_in(&world, "Boss", "[machine.Old]");
        } else {
            leaves_the_note(&world, "Boss");
        }
        if only_files {
            world.put(&format!("{BOSS}/files/machines/Desk/.own"), "new\n");
        } else {
            edited(&world, "Boss", "me@Desk", "me@new");
            edited(&world, "Boss", "k = 1", "k = 3");
        }
        let before = world.git(BOSS, &["status", "--short", "--untracked-files=all"]);
        let said = stopped(&world, "Boss", &["commit", "--push"]);
        let told = match is_new {
            true => format!("rm -q -f -- {note} and run the command again"),
            false => format!("delete {note} and run the command again"),
        };
        assert!(words(&said).replace('`', "").contains(&told), "{said}");
        let after = world.git(BOSS, &["status", "--short", "--untracked-files=all"]);
        assert_eq!(after, before);
        if is_new {
            keeps_the_rename_as_told(&world, &said);
        } else {
            std::fs::remove_file(world.dir.join(BOSS).join(&note)).unwrap();
        }
        world.works("Boss", &["commit", "--push"]);
        assert_eq!(notes_at_origin(&world).contains(&note), is_new);
        let (code, said) = world.heimr("Desk", &["sync", "--no-status"]);
        assert_eq!(code, i32::from(is_new), "{said}");
        world.heimr("Desk", &APPLY);
        let own = if is_new || !only_files { "own" } else { "new" };
        assert_eq!(world.read("Desk/.own").trim(), own);
        let k = if is_new || only_files { "1" } else { "3" };
        assert_eq!(value(&world, "Desk"), k);
    }
}

fn open_note(world: &World, mac: &str) -> String {
    let repo = format!("{mac}/.config/heimr/repo");
    let staged = [
        "diff",
        "--cached",
        "--name-only",
        "--relative",
        "--",
        ".heimr",
    ];
    world.git(&repo, &staged)
}

fn leaves_the_note(world: &World, mac: &str) {
    let repo = format!("{mac}/.config/heimr/repo");
    world.git(&repo, &["reset", "--quiet"]);
    world.git(&repo, &["checkout", "--quiet", "--", "."]);
    world.git(&repo, &["clean", "-fdq", "files"]);
    assert!(world.git(&repo, &["status", "--short"]).contains(".heimr"));
}

fn takes_the_note_away_as_told(world: &World, said: &str) {
    let mut ways = said.split('`').filter(|way| way.contains(" rm -q -f -- "));
    let way = ways.next().unwrap_or_else(|| panic!("{said}"));
    world.git("", &way.split(' ').skip(1).collect::<Vec<_>>());
}

fn goes_back_to_desk(world: &World) {
    let back = ["machine", "rename", "Old", "Desk", "--follow", "--yes"];
    world.works("Desk", &back);
    for command in [&["sync", "--no-status"][..], &APPLY] {
        let said = world.works("Desk", command);
        assert!(!said.contains("machine rename"), "{said}");
    }
    assert_eq!(value(world, "Desk"), "1");
}

#[test]
fn a_rename_taken_back_with_git_takes_its_note_along() {
    let ways: [&[&str]; 3] = [
        &["reset", "--quiet", "--hard"],
        &["stash", "--quiet"],
        &["restore", "--staged", "--worktree", "."],
    ];
    for (way, command) in ways.iter().enumerate() {
        for by in ["Boss", "Desk"] {
            let world = three(&format!("taken-back-{way}-{by}"));
            world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
            let repo = format!("{by}/.config/heimr/repo");
            world.git(&repo, command);
            assert_eq!(world.git(&repo, &["status", "--short"]), "", "{way}");
            if by == "Desk" {
                for command in [&APPLY[..], &["commit"], &["sync", "--no-status"]] {
                    world.heimr("Desk", command);
                    assert_eq!(value(&world, "Desk"), "1");
                }
                let said = stopped(&world, "Desk", &APPLY);
                assert!(
                    said.contains("whether the rename to [machine.Old] holds"),
                    "{said}"
                );
                goes_back_to_desk(&world);
            }
            world.works(by, &["set", "appearance", "dark", "true"]);
            world.works(by, &["commit", "--push"]);
            assert_eq!(notes_at_origin(&world), AS_BEFORE, "{way} {by}");
            world.works("Desk", &["sync", "--no-status"]);
            world.works("Desk", &APPLY);
            assert_eq!(value(&world, "Desk"), "1");
        }
    }
}

#[test]
fn a_note_without_its_rename_stops_the_commit_and_the_mac_it_is_about() {
    let ways: [&[&[&str]]; 4] = [
        &[&["restore", "heimr.toml"]],
        &[&["restore", "--staged", "."], &["restore", "."]],
        &[&["reset", "--quiet"], &["stash", "--quiet"]],
        &[
            &["add", "--all"],
            &["checkout", "--quiet", "HEAD", "--", "."],
        ],
    ];
    for (way, commands) in ways.iter().enumerate() {
        for by in ["Boss", "Desk"] {
            let world = three(&format!("note-left-{way}-{by}"));
            world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
            let repo = format!("{by}/.config/heimr/repo");
            let note = open_note(&world, by);
            for command in *commands {
                world.git(&repo, command);
            }
            let before = world.git(&repo, &["status", "--short"]);
            let set = ["capture", "--all", "--yes"];
            for command in [&["commit", "--push"][..], &APPLY, &set] {
                let (code, said) = world.heimr(by, command);
                let is_asked = by == "Desk" || command[0] == "commit";
                let told = "does not show plainly whether that still holds";
                assert_eq!(words(&said).contains(told), is_asked, "{way} {by}: {said}");
                assert_eq!(code == 1, is_asked, "{way} {by}: {said}");
            }
            if by == "Desk" {
                let (_, said) = world.agent_runs("Desk");
                assert!(said.contains("does not show plainly"), "{said}");
                assert_eq!(value(&world, "Desk"), "1");
            }
            assert_eq!(world.git(&repo, &["status", "--short"]), before);
            let is_staged = open_note(&world, by) == note;
            let said = stopped(&world, by, &["commit"]);
            if is_staged {
                takes_the_note_away_as_told(&world, &said);
            } else {
                assert!(said.contains(&format!("delete {note} ")), "{said}");
                std::fs::remove_file(world.dir.join(&repo).join(&note)).unwrap();
            }
            assert_eq!(open_note(&world, by), "");
            let _ = std::fs::remove_dir_all(world.dir.join(&repo).join("files/machines/Old"));
            world.git(&repo, &["checkout", "--quiet", "HEAD", "--", "files"]);
            if by == "Desk" {
                stopped(&world, "Desk", &APPLY);
                goes_back_to_desk(&world);
            }
            world.heimr(by, &["commit", "--push"]);
            assert!(!notes_at_origin(&world).contains(".heimr"), "{way} {by}");
        }
    }
}

#[test]
fn a_rename_comes_back_from_the_stash_with_its_note() {
    for by in ["Boss", "Desk"] {
        for reset_first in [false, true] {
            let world = three(&format!("stash-{by}-{reset_first}"));
            let repo = format!("{by}/.config/heimr/repo");
            world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
            let note = open_note(&world, by);
            if reset_first {
                world.git(&repo, &["reset", "--quiet"]);
                world.git(&repo, &["add", "files"]);
            }
            world.git(&repo, &["stash", "--quiet"]);
            world.put(&format!("{repo}/README"), "x\n");
            world.git(&repo, &["add", "README"]);
            world.git(&repo, &["commit", "--quiet", "-m", "other"]);
            world.git(&repo, &["stash", "pop", "--quiet"]);
            let said = world.works(by, &["commit", "--push"]);
            assert!(!said.contains(".heimr"), "{said}");
            assert!(notes_at_origin(&world).contains(&note), "{by}");
            world.git(BOSS, &["pull", "--quiet"]);
            a_new_desk(&world, "Boss");
            runs_everything(&world, "Desk");
            assert_eq!(value(&world, "Desk"), "1", "{by}");
        }
    }
}

#[test]
fn a_swap_of_names_comes_back_from_the_stash_with_its_notes() {
    let world = three("swap-stash");
    renamed(&world, &DESK_AND_MINI_SWAPPED);
    let notes = open_note(&world, "Boss");
    assert_eq!(notes.lines().count(), 3, "{notes}");
    world.git(BOSS, &["stash", "--quiet"]);
    world.works("Boss", &["set", "appearance", "dark", "true"]);
    world.works("Boss", &["commit", "--push"]);
    assert!(!notes_at_origin(&world).contains(".heimr"));
    world.git(BOSS, &["stash", "pop", "--quiet"]);
    world.works("Boss", &["commit", "--push"]);
    let there = notes_at_origin(&world);
    assert!(notes.lines().all(|note| there.contains(note)), "{there}");
}

#[test]
fn git_takes_the_note_of_a_rename_into_its_own_commits() {
    let ways: [&[&[&str]]; 2] = [
        &[&["commit", "--quiet", "-a", "-m", "all"]],
        &[&["add", "heimr.toml"], &["commit", "--quiet", "-m", "one"]],
    ];
    for (way, commands) in ways.iter().enumerate() {
        let world = three(&format!("by-git-{way}"));
        renamed(&world, &[("Desk", "Old")]);
        let note = open_note(&world, "Boss");
        for command in *commands {
            world.git(BOSS, command);
        }
        world.git(BOSS, &["push", "--quiet"]);
        assert!(notes_at_origin(&world).contains(&note), "{way}");
    }
}

#[test]
fn a_rename_committed_without_its_note_is_asked_about_and_can_be_kept() {
    for by in ["Boss", "Desk"] {
        let world = three(&format!("toml-alone-{by}"));
        let repo = format!("{by}/.config/heimr/repo");
        world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
        let note = open_note(&world, by);
        world.git(&repo, &["commit", "--quiet", "-m", "x", "heimr.toml"]);
        world.git(&repo, &["push", "--quiet"]);
        let said = stopped(&world, by, &["commit", "--push"]);
        keeps_the_rename_as_told(&world, &said);
        world.works(by, &["commit", "--push"]);
        assert!(notes_at_origin(&world).contains(&note), "{by}");
        if by == "Boss" {
            world.works("Desk", &["sync", "--no-status"]);
            world.works("Desk", &FOLLOW);
        }
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "1", "{by}");
    }
}

#[test]
fn a_rename_whose_note_git_does_not_take_changes_nothing() {
    for lock in [true, false] {
        let world = three(&format!("no-note-{lock}"));
        let before = world.config("Boss");
        let block = match lock {
            true => format!("{BOSS}/.git/index.lock"),
            false => format!("{BOSS}/heimr.toml.tmp/x"),
        };
        world.put(&block, "");
        let rename = ["machine", "rename", "Desk", "Old", "--yes"];
        let said = stopped(&world, "Boss", &rename);
        assert_eq!(said.contains("Git did not take the note"), lock, "{said}");
        assert!(!said.contains("halfway"), "{said}");
        assert_eq!(world.config("Boss"), before);
        std::fs::remove_file(world.dir.join(&block)).unwrap();
        let _ = std::fs::remove_dir(world.dir.join(BOSS).join("heimr.toml.tmp"));
        assert_eq!(world.git(BOSS, &["status", "--short"]), "", "{lock}");
        world.works("Boss", &rename);
        world.works("Boss", &["commit", "--push"]);
        assert!(notes_at_origin(&world).contains(".heimr/renames/0001-"));
    }
}

#[test]
fn a_rename_in_a_linked_worktree_has_its_note_in_the_index_there() {
    let world = three("stash-worktree");
    let first = "Boss/first";
    std::fs::rename(world.dir.join(BOSS), world.dir.join(first)).unwrap();
    world.git(first, &["switch", "--quiet", "--detach"]);
    let there = world.at(BOSS);
    world.git(first, &["worktree", "add", "--quiet", &there, "main"]);
    renamed(&world, &[("Desk", "Old")]);
    let note = open_note(&world, "Boss");
    assert!(note.contains(".heimr/renames/0001-"), "{note}");
    assert_eq!(world.git(first, &["status", "--short"]), "");
    world.git(BOSS, &["stash", "--quiet"]);
    world.works("Boss", &["set", "appearance", "dark", "true"]);
    world.works("Boss", &["commit"]);
    assert_eq!(world.git(BOSS, &["status", "--short"]), "");
    world.git(BOSS, &["stash", "pop", "--quiet"]);
    world.works("Boss", &["commit", "--push"]);
    assert!(notes_at_origin(&world).contains(&note));
}

#[test]
fn a_note_without_its_rename_is_asked_about_in_a_subfolder_too() {
    let world = in_a_subfolder("sub-open");
    renamed(&world, &[("Desk", "Old")]);
    let note = open_note(&world, "Boss");
    assert!(note.starts_with(".heimr/renames/0001-"), "{note}");
    world.git(BOSS, &["stash", "--quiet"]);
    world.git(BOSS, &["stash", "pop", "--quiet"]);
    world.git(BOSS, &["restore", "--source", "HEAD", "heimr.toml"]);
    let said = stopped(&world, "Boss", &["commit"]);
    assert!(said.contains(&format!("rm -q -f -- {note}`")), "{said}");
    edited(&world, "Boss", "[machine.Desk]", "[machine.Old]");
    world.works("Boss", &["commit", "--push"]);
    let listed = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    assert!(listed.contains(&format!("macs/{note}")), "{listed}");
}

#[test]
fn a_mac_that_no_commit_knows_is_renamed_without_a_note() {
    let world = three("never-there");
    world.works("Boss", &["machine", "add", "Lab"]);
    renamed(&world, &[("Lab", "Shop")]);
    assert_eq!(open_note(&world, "Boss"), "");
    world.works("Boss", &["commit", "--push"]);
    assert_eq!(notes_at_origin(&world), AS_BEFORE);
    let fresh = "Boss/fresh";
    world.git("", &["init", "--quiet", fresh]);
    world.put(&format!("{fresh}/heimr.toml"), &world.config("Boss"));
    let repo = world.at(fresh);
    let run = |args: &[&str]| {
        let all = [&["--repo", &repo, "--machine", "Boss"], args].concat();
        world.works("Boss", &all)
    };
    run(&["machine", "rename", "Desk", "Old", "--yes"]);
    run(&["commit"]);
    let listed = world.git(fresh, &["ls-tree", "-r", "--name-only", "HEAD"]);
    assert_eq!(listed, "heimr.toml");
}

#[test]
fn a_rename_there_and_back_asks_nothing() {
    for (first, second) in [
        ("", ""),
        ("commit", ""),
        ("commit", "commit"),
        ("", "reset"),
    ] {
        let world = three(&format!("there-back-{first}-{second}"));
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        if first == "commit" {
            world.works("Desk", &["commit", "--push"]);
        }
        let back = ["machine", "rename", "Old", "Desk", "--yes"];
        world.works("Desk", &back);
        match second {
            "commit" => drop(world.works("Desk", &["commit", "--push"])),
            "reset" => drop(world.git(REPO, &["reset", "--quiet", "--hard"])),
            _ => {}
        }
        agent_goes_on(&world, "Desk", "1");
        for command in [&["status"][..], &APPLY, &["commit", "--push"]] {
            let (code, said) = world.heimr("Desk", command);
            assert_eq!(code, 0, "{first} {second} {command:?}: {said}");
            assert!(!said.contains("machine rename"), "{said}");
        }
    }
}

#[test]
fn an_open_rename_of_another_mac_does_not_hold_this_one_back() {
    let world = three("not-mine");
    world.works("Desk", &["machine", "rename", "Mini", "Lab", "--yes"]);
    leaves_the_note(&world, "Desk");
    edited(&world, "Desk", "k = 1", "k = 6");
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "6");
    let rename = ["machine", "rename", "Mini", "Shop", "--yes"];
    for command in [&["commit"][..], &rename] {
        let said = stopped(&world, "Desk", command);
        let told = "[machine.Mini] was renamed to [machine.Lab] here, and heimr.toml does not show plainly";
        assert!(said.contains(told), "{said}");
    }
}

#[test]
fn a_name_is_not_settled_while_the_note_of_its_rename_is_in_doubt() {
    let world = three("not-settled");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    leaves_the_note(&world, "Desk");
    for (old, new, how) in [("Desk", "Old", "--keep"), ("Old", "Desk", "--follow")] {
        let settle = ["machine", "rename", old, new, how];
        let said = stopped(&world, "Desk", &settle);
        assert!(said.contains("does not show plainly"), "{how}: {said}");
    }
}

#[test]
fn a_name_is_not_handed_on_between_two_alike_macs_before_a_commit() {
    let world = three_with("alike", &PLAIN.replace("= 2", "= 1"));
    renamed(&world, &[("Desk", "Old")]);
    let hand_on = ["machine", "rename", "Mini", "Desk", "--yes"];
    let before = world.git(BOSS, &["status", "--short"]);
    let said = stopped(&world, "Boss", &hand_on);
    assert!(said.contains("run `heimr commit` first"), "{said}");
    assert_eq!(world.git(BOSS, &["status", "--short"]), before);
    world.works("Boss", &["commit"]);
    world.works("Boss", &hand_on);
}

#[test]
fn a_swap_taken_back_does_not_count_when_both_sections_are_changed_later() {
    let world = three("swap-changed");
    for (old, new) in DESK_AND_MINI_SWAPPED {
        world.works("Desk", &["machine", "rename", old, new, "--yes"]);
    }
    leaves_the_note(&world, "Desk");
    edited(&world, "Desk", "k = 1", "k = 5");
    edited(&world, "Desk", "k = 2", "k = 6");
    let said = stopped(&world, "Desk", &APPLY);
    assert!(said.contains("does not show plainly"), "{said}");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_note_does_not_count_for_a_section_that_came_after_the_old_one_went() {
    let world = three("came-after");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    leaves_the_note(&world, "Desk");
    let (desk, old) = (section("Desk", 1), section("Old", 9));
    edited(&world, "Desk", &desk, "");
    world.git(REPO, &["commit", "--quiet", "-m", "x", "heimr.toml"]);
    edited(
        &world,
        "Desk",
        "[machine.Mini]",
        &format!("{old}[machine.Mini]"),
    );
    let said = stopped(&world, "Desk", &APPLY);
    assert!(said.contains("does not show plainly"), "{said}");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_name_an_earlier_commit_had_is_warned_about() {
    let world = three("had-before");
    let said = world.works("Boss", &["machine", "add", "Lab"]);
    assert!(!said.contains("an earlier commit"), "{said}");
    world.without_files_of("Boss", "Desk");
    world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let add = ["machine", "add", "Desk", "--ssh", "me@new"];
    let said = world.works("Boss", &add);
    let told = "an earlier commit had [machine.Desk] too; if another Mac still uses that name, it takes the new section for its own";
    assert!(said.contains(told), "{said}");
    renamed(&world, &[("Mini", "Shop")]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "add", "Mini"]);
    assert!(!said.contains("an earlier commit"), "{said}");
    assert!(said.contains("changes nothing until then"), "{said}");
}

#[test]
fn a_rename_without_a_note_is_no_promise_that_the_mac_holds_back() {
    let world = three("no-promise");
    edited(&world, "Boss", "[machine.Desk]", "[machine.Old]");
    let files = world.dir.join(BOSS).join("files/machines");
    std::fs::rename(files.join("Desk"), files.join("Old")).unwrap();
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    assert!(
        said.contains("the Mac that is Old now was called Desk before"),
        "{said}"
    );
    let told = "without a note of that rename in the repository, heimr on that Mac takes the new section of Desk for its own until then";
    assert!(said.contains(told), "{said}");
    assert!(!said.contains("changes nothing"), "{said}");
}

fn by_shell(world: &World, mac: &str, script: &str) {
    let repo = format!("{mac}/.config/heimr/repo");
    let mut shell = world.command(mac, "/bin/sh");
    let out = shell.args(["-c", script]).current_dir(world.dir.join(repo));
    let out = out.env("GIT_EDITOR", "true").output().unwrap();
    assert!(out.status.success(), "{script}: {}", text(&out));
}

fn a_new_old(world: &World, mac: &str) {
    world.heimr(mac, &["sync", "--no-status"]);
    typed_in(world, mac, "[machine.Old]\ndefaults.\"dev.t\".k = 4");
    let own = format!("{mac}/.config/heimr/repo/files/machines/Old/.own");
    world.put(&own, "of the new one\n");
    world.works(mac, &["commit", "--push"]);
}

fn never_takes_a_new_old(world: &World, case: &str) {
    let said = stopped(world, "Desk", &APPLY);
    assert!(said.contains("heimr changes nothing"), "{case}: {said}");
    assert_eq!(value(world, "Desk"), "1", "{case}");
    by_shell(world, "Desk", "git push -q");
    a_new_old(world, "Mini");
    runs_everything(world, "Desk");
    let said = stopped(world, "Desk", &APPLY);
    assert!(said.contains("heimr changes nothing"), "{case}: {said}");
    assert_eq!(value(world, "Desk"), "1", "{case}");
}

fn asks_nothing(world: &World, mac: &str, case: &str) {
    for command in [
        &["sync", "--no-status"][..],
        &["status"],
        &APPLY,
        &["commit"],
    ] {
        let (code, said) = world.heimr(mac, command);
        assert_eq!(code, 0, "{case} {command:?}: {said}");
        assert!(
            !said.contains("changes nothing"),
            "{case} {command:?}: {said}"
        );
        assert!(!said.contains("--keep"), "{case} {command:?}: {said}");
    }
    let (code, said) = world.agent_runs(mac);
    assert_eq!(code, 0, "{case}: {said}");
}

#[test]
fn a_note_committed_without_its_rename_never_gives_the_mac_a_new_section() {
    let ways = [
        "git restore heimr.toml; git commit -qm note -- .heimr",
        "git commit -qm note -- .heimr; git reset -q --hard; git clean -fdq files",
        "echo x > README; git add README; git commit -qm readme; git reset -q --hard",
        "git stash -q -- heimr.toml; git commit -qam half; git stash drop -q",
    ];
    for (n, way) in ways.iter().enumerate() {
        let world = three(&format!("note-alone-{n}"));
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        by_shell(&world, "Desk", way);
        never_takes_a_new_old(&world, way);
        let back = ["machine", "rename", "Old", "Desk", "--follow", "--yes"];
        world.works("Desk", &back);
        asks_nothing(&world, "Desk", way);
        assert_eq!(value(&world, "Desk"), "1", "{way}");
    }
}

#[test]
fn a_rename_that_loses_in_a_merge_never_gives_the_mac_a_new_section() {
    let ours = "git checkout --ours heimr.toml; git add heimr.toml";
    let ways = [
        format!("! git merge -q side; {ours}; git commit -q --no-edit"),
        "git merge -q --no-edit -X ours side".to_string(),
        format!("! git cherry-pick side; {ours}; git cherry-pick --continue"),
        format!("git switch -q side; ! git rebase -q main; {ours}; git rebase --continue; git switch -q main; git merge -q --ff-only side"),
    ];
    for (n, way) in ways.iter().enumerate() {
        let world = three(&format!("loses-{n}"));
        by_shell(&world, "Desk", "git switch -q -c side");
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        by_shell(&world, "Desk", "git commit -qam side; git switch -q main; perl -0pi -e 's/\\[machine.Desk\\]\\n/# mine\\n[machine.Desk]\\n# here\\n/' heimr.toml; git commit -qam main");
        by_shell(&world, "Desk", way);
        assert!(
            world.git(REPO, &["ls-files", ".heimr"]).contains("0001-"),
            "{way}"
        );
        never_takes_a_new_old(&world, way);
    }
}

const EDITS_DESK: &str = "perl -0pi -e 's/\\[machine.Desk\\]\\n/# mine\\n[machine.Desk]\\n# here\\n/' heimr.toml; git commit -qam main";

fn sees_it(world: &World, how: &str) {
    match how {
        "agent" => drop(world.agent_runs("Desk")),
        "status" => drop(world.heimr("Desk", &["status"])),
        _ => drop(world.heimr("Desk", &APPLY)),
    }
}

fn settled_and_lost(end: &str, lose: &str) {
    let ways = [
        ("commit", "agent"),
        ("agent", "status"),
        ("apply", "agent"),
        ("status", "apply"),
        ("commit", "status"),
    ];
    for (how, first) in ways {
        let case = format!("lost-{end}-{how}-{first}");
        let world = three(&case);
        if end == "pull" {
            by_shell(&world, "Boss", &format!("{EDITS_DESK}; git push -q"));
        } else {
            by_shell(&world, "Desk", "git switch -q -c side");
        }
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        if how == "commit" {
            world.works("Desk", &["commit"]);
        } else {
            by_shell(&world, "Desk", "git commit -qam side");
            sees_it(&world, how);
        }
        assert_eq!(is_unsettled(&world), how == "status", "{case}");
        by_shell(&world, "Desk", lose);
        sees_it(&world, first);
        assert!(is_unsettled(&world), "{case}");
        by_shell(&world, "Desk", "git push -q");
        a_new_old(&world, "Mini");
        by_shell(&world, "Desk", "git pull -q --ff-only");
        world.agent_runs("Desk");
        runs_everything(&world, "Desk");
        assert_eq!(value(&world, "Desk"), "1", "{case}");
        assert_eq!(world.read("Desk/.own"), "own\n", "{case}");
        let said = stopped(&world, "Desk", &APPLY);
        assert!(said.contains("heimr changes nothing"), "{case}: {said}");
    }
}

fn is_unsettled(world: &World) -> bool {
    let state = world.state_of("Desk");
    let named = state["named"].as_array().unwrap();
    named.iter().any(|one| one["unsettled"] == true)
}

#[test]
fn a_settled_name_that_loses_in_a_merge_is_asked_about_again() {
    let lose = format!("git switch -q main; {EDITS_DESK}; ! git merge -q side; git checkout --ours heimr.toml; git add heimr.toml; git commit -q --no-edit");
    settled_and_lost("merge", &lose);
}

#[test]
fn a_settled_name_that_loses_in_a_rebase_is_asked_about_again() {
    let lose = format!("git switch -q main; {EDITS_DESK}; git switch -q side; ! git rebase -q main; git checkout --ours heimr.toml; git add heimr.toml; git rebase --continue; git branch -f main side; git switch -q main");
    settled_and_lost("rebase", &lose);
}

#[test]
fn a_settled_name_that_loses_when_git_pulls_is_asked_about_again() {
    settled_and_lost("pull", "! git pull -q --rebase; git checkout --ours heimr.toml; git add heimr.toml; git rebase --continue");
}

#[test]
fn a_settled_name_that_is_put_back_by_hand_is_asked_about_again() {
    settled_and_lost("hand", "git switch -q main; git merge -q side; git checkout HEAD~1 -- heimr.toml; git commit -qm back");
}

fn lost_on_boss(case: &str) -> World {
    let world = three(case);
    by_shell(&world, "Mini", &format!("{EDITS_DESK}; git push -q"));
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    by_shell(&world, "Boss", "! git pull -q --rebase; git checkout --ours heimr.toml; git add heimr.toml; git rebase --continue; git push -q");
    world.put("Desk/name", "Old");
    world
}

fn asks_which_of_the_two(world: &World) {
    let said = stopped(world, "Desk", &APPLY);
    assert!(said.contains("heimr changes nothing"), "{said}");
    for way in ["--follow", "--keep"] {
        let way = format!("heimr machine rename Desk Old {way}");
        assert!(said.contains(&way), "{said}");
    }
}

#[test]
fn a_computer_name_alone_never_follows_a_rename_that_was_lost() {
    for between in ["nothing", "agent", "status", "apply", "sync"] {
        for first in ["agent", "apply"] {
            let case = format!("by-computer-name-{between}-{first}");
            let world = lost_on_boss(&case);
            match between {
                "nothing" => {}
                "sync" => drop(world.heimr("Desk", &["sync", "--no-status"])),
                seen => {
                    by_shell(&world, "Desk", "git pull -q --ff-only");
                    sees_it(&world, seen);
                }
            }
            a_new_old(&world, "Mini");
            by_shell(&world, "Desk", "git pull -q --ff-only");
            sees_it(&world, first);
            runs_everything(&world, "Desk");
            assert_eq!(value(&world, "Desk"), "1", "{case}");
            assert_eq!(world.read("Desk/.own"), "own\n", "{case}");
            asks_which_of_the_two(&world);
            world.works("Desk", &KEEP);
            asks_nothing(&world, "Desk", &case);
            assert_eq!(value(&world, "Desk"), "1", "{case}");
        }
    }
}

#[test]
fn a_new_mac_under_the_old_name_costs_a_mac_with_the_new_computer_name_one_question() {
    let world = three("new-desk-by-name");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    a_new_desk(&world, "Boss");
    world.put("Desk/name", "Old");
    runs_everything(&world, "Desk");
    assert_eq!(value(&world, "Desk"), "1");
    asks_which_of_the_two(&world);
    world.works("Desk", &FOLLOW);
    asks_nothing(&world, "Desk", "followed");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_swap_after_the_computer_names_asks_each_of_the_two_once() {
    let world = three("swap-by-name");
    renamed(&world, &DESK_AND_MINI_SWAPPED);
    world.works("Boss", &["commit", "--push"]);
    for (mac, new, k) in [("Desk", "Mini", "1"), ("Mini", "Desk", "2")] {
        world.put(&format!("{mac}/name"), new);
        runs_everything(&world, mac);
        assert_eq!(value(&world, mac), k);
        stopped(&world, mac, &APPLY);
        let follow = ["machine", "rename", mac, new, "--follow", "--yes"];
        world.works(mac, &follow);
        asks_nothing(&world, mac, "swapped");
        assert_eq!(value(&world, mac), k);
    }
}

#[test]
fn a_rename_to_the_computer_name_asks_nothing_whenever_the_name_changed() {
    for early in [true, false] {
        for first in ["agent", "apply", "status"] {
            let case = format!("name-first-{early}-{first}");
            let world = three(&case);
            renamed(&world, &[("Desk", "Old")]);
            world.works("Boss", &["commit", "--push"]);
            if early {
                world.put("Desk/name", "Old");
            }
            by_shell(&world, "Desk", "git pull -q --ff-only");
            world.put("Desk/name", "Old");
            sees_it(&world, first);
            asks_nothing(&world, "Desk", &case);
            assert_eq!(value(&world, "Desk"), "1", "{case}");
        }
    }
}

#[test]
fn a_first_apply_under_the_new_computer_name_is_the_last_word() {
    let world = three("first-apply-by-name");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    edited(&world, "Boss", "k = 1", "k = 5");
    world.works("Boss", &["commit", "--push"]);
    by_shell(&world, "Desk", "git pull -q --ff-only");
    world.put("Desk/name", "Old");
    world.works("Desk", &APPLY);
    asks_nothing(&world, "Desk", "applied");
    assert_eq!(value(&world, "Desk"), "5");
}

#[test]
fn a_name_that_came_back_leaves_the_one_between_to_a_new_mac() {
    let world = three("there-and-back");
    for (old, new) in [("Desk", "Lab"), ("Lab", "Desk")] {
        renamed(&world, &[(old, new)]);
        world.works("Boss", &["commit", "--push"]);
    }
    runs_everything(&world, "Desk");
    asks_nothing(&world, "Desk", "back");
    typed_in(&world, "Boss", "[machine.Lab]\ndefaults.\"dev.t\".k = 4");
    world.works("Boss", &["commit", "--push"]);
    asks_nothing(&world, "Desk", "a new one between");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_that_ran_under_its_new_computer_name_leaves_the_old_name_to_a_new_mac() {
    for (first, k) in [("agent", "1"), ("apply", "1"), ("apply", "5")] {
        let case = format!("ran-by-name-{first}-{k}");
        let world = three(&case);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit", "--push"]);
        edited(&world, "Boss", "k = 1", &format!("k = {k}"));
        world.heimr("Boss", &["commit", "--push"]);
        by_shell(&world, "Desk", "git pull -q --ff-only");
        world.put("Desk/name", "Old");
        sees_it(&world, first);
        a_new_desk(&world, "Boss");
        by_shell(&world, "Desk", "git pull -q --ff-only");
        asks_nothing(&world, "Desk", &case);
        assert_eq!(value(&world, "Desk"), k, "{case}");
    }
}

#[test]
fn a_computer_name_never_follows_a_rename_that_was_lost_after_another_one() {
    for last in ["Old", "Desk"] {
        let case = format!("lost-after-another-{last}");
        let world = three(&case);
        renamed(&world, &[("Desk", "Lab")]);
        world.works("Boss", &["commit", "--push"]);
        renamed(&world, &[("Lab", last)]);
        by_shell(&world, "Boss", &format!("git add -A; git commit -qm on; git checkout -q HEAD~1 -- heimr.toml files; git rm -rfq files/machines/{last}; git commit -qm lost; git push -q"));
        by_shell(&world, "Boss", &format!("printf '\\n[machine.{last}]\\n[machine.{last}.defaults.\"dev.t\"]\\nk = 4\\n' >> heimr.toml; git add -A; git commit -qm new; git push -q"));
        world.put("Desk/name", last);
        runs_everything(&world, "Desk");
        assert_eq!(value(&world, "Desk"), "1", "{case}");
        let said = stopped(&world, "Desk", &APPLY);
        let named = ["Lab", "Old"].map(|to| format!("heimr machine rename Desk {to} --follow"));
        let kept = ["heimr machine rename Desk Lab --keep", &named[0]].map(String::from);
        for way in if last == "Old" { &named } else { &kept } {
            assert!(said.contains(way), "{case} {said}");
        }
        world.works(
            "Desk",
            &["machine", "rename", "Desk", "Lab", "--follow", "--yes"],
        );
        asks_nothing(&world, "Desk", &case);
        assert_eq!(value(&world, "Desk"), "1", "{case}");
    }
}

#[test]
fn a_section_for_a_name_a_lost_rename_led_to_says_whose_files_are_there() {
    let world = lost_on_boss("whose-files");
    let said = words(&world.works("Boss", &["machine", "add", "Old"]));
    let told = "files/machines/Old already holds 1 file: [machine.Desk] was renamed to [machine.Old], and heimr.toml does not have that rename any more, so move them back to files/machines/Desk if they are still for Desk";
    assert!(said.contains(told), "{said}");
    assert!(!said.contains("Old receives them"), "{said}");

    let world = three("nobodys-files");
    world.put(&format!("{BOSS}/files/machines/Old/.own"), "left\n");
    let said = words(&world.works("Boss", &["machine", "add", "Old"]));
    assert!(
        said.contains("already holds 1 file, and Old receives them"),
        "{said}"
    );
}

#[test]
fn a_name_lost_in_the_run_that_pulls_is_unsettled_in_the_state_at_once() {
    let world = three("lost-in-sync");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    assert!(!is_unsettled(&world));
    by_shell(
        &world,
        "Boss",
        "git pull -q; git checkout HEAD~1 -- heimr.toml; git commit -qm back; git push -q",
    );
    world.heimr("Desk", &["sync", "--no-status"]);
    a_new_old(&world, "Mini");
    by_shell(&world, "Desk", "git pull -q --ff-only");
    runs_everything(&world, "Desk");
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_name_that_comes_back_is_settled_again() {
    let world = three("comes-back");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit"]);
    by_shell(&world, "Desk", "git checkout HEAD~1 -- heimr.toml");
    let said = stopped(&world, "Desk", &APPLY);
    assert!(said.contains("heimr changes nothing"), "{said}");
    assert!(is_unsettled(&world));
    by_shell(&world, "Desk", "git checkout HEAD -- heimr.toml");
    asks_nothing(&world, "Desk", "comes back");
    assert!(!is_unsettled(&world));
}

#[test]
fn two_renames_in_a_row_that_are_lost_never_give_the_mac_a_new_section() {
    let ways = [
        "git reset -q --hard; git clean -fdq files",
        "echo x > README; git add README; git commit -qm n; git reset -q --hard; git clean -fdq files",
        "git commit -qm n; git reset -q --hard; git checkout -q $(git log --format=%h | tail -1) -- heimr.toml files; git commit -qm back",
    ];
    for between in ["heimr", "git commit -qam a"] {
        for (n, way) in ways.iter().enumerate() {
            let case = format!("two-in-a-row-{}-{n}", between.len());
            let world = three(&case);
            world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
            match between {
                "heimr" => drop(world.works("Desk", &["commit"])),
                git => by_shell(&world, "Desk", git),
            }
            world.works("Desk", &["machine", "rename", "Old", "Neu", "--yes"]);
            by_shell(&world, "Desk", way);
            sees_it(&world, "agent");
            by_shell(&world, "Desk", "git push -q; git fetch -q");
            world.heimr("Mini", &["sync", "--no-status"]);
            for name in ["Desk", "Old", "Neu"] {
                let header = format!("[machine.{name}]");
                if !world.config("Mini").contains(&header) {
                    typed_in(&world, "Mini", &section(name, 4));
                }
            }
            world.works("Mini", &["commit", "--push"]);
            by_shell(&world, "Desk", "git pull -q --ff-only");
            runs_everything(&world, "Desk");
            assert_eq!(value(&world, "Desk"), "1", "{case}");
        }
    }
}

#[test]
fn a_rename_waits_until_the_one_before_it_is_committed_whole() {
    let says = "run `heimr commit` first, then this command again";
    for by in ["Boss", "Desk"] {
        let world = three(&format!("one-after-the-other-{by}"));
        let repo = format!("{by}/.config/heimr/repo");
        let next = ["machine", "rename", "Old", "Neu", "--yes"];
        world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
        by_shell(
            &world,
            by,
            "echo x > README; git add README; git commit -qm readme",
        );
        let before = world.git(&repo, &["status", "--short"]);
        let said = stopped(&world, by, &next);
        assert!(said.contains(says), "{said}");
        assert_eq!(world.git(&repo, &["status", "--short"]), before);
        world.works(by, &["commit"]);
        world.works(by, &next);
        world.works(by, &["commit", "--push"]);
        assert!(notes_at_origin(&world).contains("0002-"), "{by}");
        if by == "Boss" {
            world.works("Desk", &["sync", "--no-status"]);
            let follow = ["machine", "rename", "Desk", "Neu", "--follow", "--yes"];
            world.works("Desk", &follow);
        }
        asks_nothing(&world, "Desk", by);
        assert_eq!(value(&world, "Desk"), "1", "{by}");
    }
}

#[test]
fn a_profile_rename_waits_until_the_one_before_it_is_committed_whole() {
    let world = three("profiles-one-after-the-other");
    typed_in(&world, "Boss", "[profile.work]\ndefaults.\"dev.t\".z = 1");
    world.works("Boss", &["commit"]);
    world.works("Boss", &["profile", "rename", "work", "office", "--yes"]);
    by_shell(
        &world,
        "Boss",
        "echo x > README; git add README; git commit -qm readme",
    );
    let next = ["profile", "rename", "office", "studio", "--yes"];
    let said = stopped(&world, "Boss", &next);
    assert!(said.contains("run `heimr commit` first"), "{said}");
    world.works("Boss", &["commit"]);
    world.works("Boss", &next);
}

#[test]
fn a_run_in_the_middle_of_a_merge_does_not_settle_the_new_name() {
    let world = three("in-the-middle");
    by_shell(&world, "Desk", "git switch -q -c side");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    by_shell(&world, "Desk", "git commit -qam side; git switch -q main; echo x > README; git add README; git commit -qm main; git merge -q --no-ff --no-commit side");
    let said = world.works("Desk", &APPLY);
    assert!(!said.contains("changes nothing"), "{said}");
    by_shell(
        &world,
        "Desk",
        "git checkout HEAD -- heimr.toml; git commit -q --no-edit",
    );
    never_takes_a_new_old(&world, "merge");
}

#[test]
fn a_rename_is_only_offered_to_be_kept_when_the_new_section_is_there() {
    let world = three("not-kept");
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    by_shell(&world, "Boss", "git restore heimr.toml");
    let said = stopped(&world, "Boss", &["commit"]);
    assert!(said.contains("if it was reverted"), "{said}");
    assert!(!said.contains("if it holds"), "{said}");
    typed_in(&world, "Boss", "[machine.Old]\ndefaults.\"dev.t\".k = 1");
    let said = stopped(&world, "Boss", &["commit"]);
    assert!(said.contains("if it holds"), "{said}");
}

#[test]
fn a_mac_is_not_offered_a_name_without_a_section_first() {
    for renamed_too in [false, true] {
        let world = three(&format!("no-section-first-{renamed_too}"));
        if renamed_too {
            world.put("Desk/name", "Old");
        }
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        by_shell(&world, "Desk", "git commit -qam r; git rm -q --cached .heimr/renames/*.toml; git commit -q --amend --no-edit; rm -rf .heimr");
        let (_, said) = world.heimr("Desk", &APPLY);
        let offered = |line: &&str| line.trim().starts_with("heimr machine rename ");
        let first = said
            .lines()
            .find(offered)
            .unwrap_or_else(|| panic!("{said}"));
        let words: Vec<&str> = first.split_whitespace().skip(1).collect();
        let mut words = words;
        if words.contains(&"--follow") {
            words.push("--yes");
        }
        let (code, answer) = world.heimr("Desk", &words);
        assert_eq!(code, 0, "{said}\n{answer}");
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "1");
    }
}

#[test]
fn a_refused_rename_leaves_nothing_behind() {
    for (block, free) in [
        ("touch .git/index.lock", "rm .git/index.lock"),
        ("chflags uchg heimr.toml", "chflags nouchg heimr.toml"),
    ] {
        let world = three(&format!("nothing-behind-{}", block.len()));
        by_shell(&world, "Boss", block);
        let rename = ["machine", "rename", "Desk", "Old", "--yes"];
        stopped(&world, "Boss", &rename);
        by_shell(&world, "Boss", free);
        assert!(!world.dir.join(BOSS).join(".heimr").exists(), "{block}");
        assert!(
            !world.dir.join(BOSS).join("heimr.toml.tmp").exists(),
            "{block}"
        );
        assert_eq!(world.git(BOSS, &["status", "--short"]), "", "{block}");
        world.works("Boss", &rename);
    }
}

#[test]
fn a_rename_that_heimr_commits_asks_nothing_afterwards() {
    let back = [("Desk", "Old"), ("Old", "Desk")];
    let cases: [(&str, &[(&str, &str)]); 3] = [
        ("one", &back[..1]),
        ("swap", &DESK_AND_MINI_SWAPPED),
        ("back", &back),
    ];
    for state in ["now", "0.3.2", "0.3.0"] {
        for (case, steps) in cases {
            for push in [true, false] {
                let case = format!("settled-{state}-{case}-{push}");
                let world = three(&case);
                match state {
                    "0.3.2" => was_set_up_with_0_3_2(&world, "Desk"),
                    "0.3.0" => forgets_whose_state_it_is(&world, "Desk"),
                    _ => {}
                }
                for (old, new) in steps {
                    world.works("Desk", &["machine", "rename", old, new, "--yes"]);
                }
                match push {
                    true => drop(world.works("Desk", &["commit", "--push"])),
                    false => drop(world.works("Desk", &["commit"])),
                }
                asks_nothing(&world, "Desk", &case);
                assert_eq!(value(&world, "Desk"), "1", "{case}");
            }
        }
    }
}

#[test]
fn a_new_mac_under_the_old_name_asks_nothing_once_the_rename_is_settled() {
    let ways: [&[&[&str]]; 3] = [
        &[&["commit", "--push"]],
        &[&["commit"], &["sync", "--no-status"]],
        &[&["git"], &["sync", "--no-status"]],
    ];
    for (n, way) in ways.iter().enumerate() {
        let world = three(&format!("settled-new-{n}"));
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        for command in *way {
            match command {
                ["git"] => by_shell(&world, "Desk", "git commit -qam r; git push -q"),
                _ => drop(world.works("Desk", command)),
            }
        }
        by_shell(&world, "Desk", "git push -q");
        world.works("Boss", &["sync", "--no-status"]);
        a_new_desk(&world, "Boss");
        by_shell(&world, "Desk", "git pull -q --ff-only");
        asks_nothing(&world, "Desk", &format!("{way:?}"));
        assert_eq!(value(&world, "Desk"), "1", "{way:?}");
    }
}

#[test]
fn a_mac_that_followed_asks_nothing_when_a_new_one_gets_its_old_name() {
    let world = three("followed-settled");
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync", "--no-status"]);
    world.works("Desk", &FOLLOW);
    a_new_desk(&world, "Boss");
    by_shell(&world, "Desk", "git pull -q --ff-only");
    asks_nothing(&world, "Desk", "followed");
    assert_eq!(value(&world, "Desk"), "1");
}

fn a_new_desk(world: &World, mac: &str) {
    world.works(mac, &["machine", "add", "Desk", "--ssh", "me@new"]);
    let new = "ssh = \"me@new\"\n";
    edited(world, mac, new, &format!("{new}defaults.\"dev.t\".k = 3\n"));
    world.works(mac, &["commit", "--push"]);
}

#[test]
fn a_mac_without_an_owner_in_its_state_is_asked_when_another_one_got_its_name() {
    for (pulled, first) in [(true, None), (true, Some("status")), (false, None)] {
        let world = three(&format!("no-owner-{pulled}-{}", first.is_some()));
        forgets_whose_state_it_is(&world, "Desk");
        world.without_files_of("Boss", "Desk");
        world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
        renamed(&world, &[("Mini", "Desk")]);
        world.works("Boss", &["commit", "--push"]);
        if pulled {
            world.git(REPO, &["pull", "--quiet"]);
        } else {
            world.heimr("Desk", &["sync", "--no-status"]);
        }
        if let Some(command) = first {
            world.heimr("Desk", &[command]);
            world.heimr("Desk", &["commit"]);
        }
        let said = stopped(&world, "Desk", &APPLY);
        assert!(said.contains("--keep"), "{said}");
        assert_eq!(value(&world, "Desk"), "1", "{pulled}");
        world.works("Desk", &["machine", "rename", "Desk", "Mini", "--keep"]);
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "2", "{pulled}");
    }
}

#[test]
fn a_new_name_that_another_mac_got_meanwhile_is_not_taken_when_the_old_one_is_gone() {
    for removed in [true, false] {
        let world = three(&format!("taken-meanwhile-{removed}"));
        world.works("Mini", &["machine", "rename", "Mini", "Lab", "--yes"]);
        world.works("Mini", &["commit"]);
        if removed {
            std::fs::remove_dir_all(world.dir.join(BOSS).join("files/machines/Mini")).unwrap();
            world.works("Boss", &["machine", "remove", "Mini", "--yes"]);
        } else {
            world.works("Boss", &["machine", "rename", "Mini", "Third", "--yes"]);
        }
        let new = "[machine.Lab]\ndefaults.\"dev.t\".k = 9\n\n[automation]";
        edited(&world, "Boss", "[automation]", new);
        world.git(BOSS, &["reset", "--quiet", "--", ".heimr"]);
        world.git(BOSS, &["add", "--update"]);
        world.git(BOSS, &["add", "files"]);
        world.git(BOSS, &["commit", "--quiet", "-m", "by hand"]);
        world.git(BOSS, &["push", "--quiet"]);
        let said = stopped(&world, "Mini", &["commit", "--push"]);
        let there = "[machine.Lab] is there on the other side already";
        assert!(words(&said).contains(there), "{removed}: {said}");
        world.heimr("Mini", &["sync", "--no-status"]);
        world.heimr("Mini", &APPLY);
        assert_eq!(value(&world, "Mini"), "2", "{removed}");
    }
}

#[test]
fn a_new_name_with_the_same_settings_is_only_taken_when_the_files_are_the_same_too() {
    for (own, goes) in [("mini", true), ("another", false)] {
        let world = three(&format!("alike-{own}"));
        world.put(&format!("{BOSS}/files/machines/Mini/.own"), "mini\n");
        world.git(BOSS, &["add", "files"]);
        world.works("Boss", &["commit", "--push"]);
        world.works("Mini", &["sync", "--no-status"]);
        world.works("Mini", &["machine", "rename", "Mini", "Lab", "--yes"]);
        world.works("Mini", &["commit"]);
        std::fs::remove_dir_all(world.dir.join(BOSS).join("files/machines/Mini")).unwrap();
        world.works("Boss", &["machine", "remove", "Mini", "--yes"]);
        let new = "[machine.Lab]\nssh = \"me@Mini\"\ndefaults.\"dev.t\".k = 2\n\n[automation]";
        edited(&world, "Boss", "[automation]", new);
        world.put(
            &format!("{BOSS}/files/machines/Lab/.own"),
            &format!("{own}\n"),
        );
        world.git(BOSS, &["add", "--update"]);
        world.git(BOSS, &["add", "files"]);
        world.git(BOSS, &["commit", "--quiet", "-m", "by hand"]);
        world.git(BOSS, &["push", "--quiet"]);
        if goes {
            world.works("Mini", &["commit", "--push"]);
            continue;
        }
        let said = stopped(&world, "Mini", &["commit", "--push"]);
        let there = "[machine.Lab] is there on the other side already";
        assert!(words(&said).contains(there), "{said}");
    }
}

const DESK_AND_MINI_SWAPPED: [(&str, &str); 3] =
    [("Desk", "Between"), ("Mini", "Desk"), ("Between", "Mini")];

#[test]
fn a_mac_replaced_by_another_one_and_put_back_with_git_is_as_before() {
    for removed in [true, false] {
        let world = three(&format!("replaced-{removed}"));
        if removed {
            world.without_files_of("Boss", "Desk");
            world.git(BOSS, &["push", "--quiet"]);
            world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
        } else {
            world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
        }
        world.works("Boss", &["machine", "rename", "Mini", "Desk", "--yes"]);
        world.git(BOSS, &["reset", "--quiet", "--hard"]);
        world.works("Boss", &["set", "appearance", "dark", "true"]);
        world.works("Boss", &["commit", "--push"]);
        assert!(!notes_at_origin(&world).contains(".heimr"), "{removed}");
        for (mac, k) in [("Desk", "1"), ("Mini", "2")] {
            world.works(mac, &["sync", "--no-status"]);
            world.works(mac, &APPLY);
            assert_eq!(value(&world, mac), k);
        }
    }
}

#[test]
fn a_mac_whose_rename_lost_its_note_is_asked_before_it_takes_the_old_name_again() {
    let world = three("lost-note");
    world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    world.git(BOSS, &["pull", "--quiet"]);
    world.git(BOSS, &["rm", "-r", "--quiet", ".heimr"]);
    world.git(BOSS, &["commit", "--quiet", "-m", "no notes"]);
    a_new_desk(&world, "Boss");
    world.git(REPO, &["pull", "--quiet"]);
    let ways = ["Old Desk --follow", "Desk Old --follow"];
    let set = ["capture", "--all", "--yes"];
    for command in [&["sync", "--no-status"][..], &APPLY, &set] {
        let (code, said) = world.heimr("Desk", command);
        assert_eq!(code, 1, "{command:?}: {said}");
        for way in ways {
            let way = format!("heimr machine rename {way}");
            assert!(words(&said).contains(&way), "{command:?}: {said}");
        }
        assert_eq!(value(&world, "Desk"), "1");
    }
    world.works(
        "Desk",
        &["machine", "rename", "Desk", "Old", "--follow", "--yes"],
    );
    for command in [&["sync", "--no-status"][..], &APPLY] {
        let said = world.works("Desk", command);
        assert!(!said.contains("--keep"), "{said}");
    }
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn a_mac_asks_for_its_section_when_the_rename_it_followed_was_reverted() {
    for other in [None, Some("Desk"), Some("Old")] {
        let world = three(&format!("reverted-{other:?}").replace(['(', ')', '"'], ""));
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit", "--push"]);
        world.works("Desk", &["sync", "--no-status"]);
        let follow = ["machine", "rename", "Desk", "Old", "--follow", "--yes"];
        world.works("Desk", &follow);
        world.git(BOSS, &["revert", "--no-edit", "HEAD"]);
        if other.is_some() {
            let new = "[machine.Old]\ndefaults.\"dev.t\".k = 1\n\n[machine.Mini]";
            edited(&world, "Boss", "[machine.Mini]", new);
            world.works("Boss", &["commit"]);
        }
        world.git(BOSS, &["push", "--quiet"]);
        let said = stopped(&world, "Desk", &["sync", "--no-status"]);
        let ways = ["Old Desk --follow", "Desk Old --follow"];
        let there = ways.map(|way| words(&said).contains(&format!("heimr machine rename {way}")));
        assert_eq!(there, [true, other.is_some()], "{other:?}: {said}");
        let own = other.unwrap_or("Desk");
        let way = ways[usize::from(own == "Old")];
        let mut takes = vec!["machine", "rename"];
        takes.extend(way.split(' '));
        world.works("Desk", &[&takes[..], &["--yes"]].concat());
        let said = world.works("Desk", &["sync", "--no-status"]);
        assert!(!said.contains("--follow"), "{other:?}: {said}");
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "1", "{other:?}");
        let list = world.works("Desk", &["machine", "list"]);
        assert!(list.contains(own), "{other:?}: {list}");
    }
}

const NEW_OLD: &str = "[machine.Old]\nssh = \"me@other\"\ndefaults.\"dev.t\".k = ";

fn typed_in(world: &World, mac: &str, section: &str) {
    let new = format!("{section}\n\n[automation]");
    edited(world, mac, "[automation]", &new);
}

fn runs_everything(world: &World, mac: &str) {
    world.heimr(mac, &["sync", "--no-status"]);
    world.agent_runs(mac);
    world.heimr(mac, &APPLY);
}

fn thrown_away(world: &World, mac: &str, steps: &[(&str, &str)]) {
    for (old, new) in steps {
        world.works(mac, &["machine", "rename", old, new, "--yes"]);
    }
    let repo = format!("{mac}/.config/heimr/repo");
    world.git(&repo, &["reset", "--quiet", "--hard"]);
    world.git(&repo, &["clean", "-fdq", "files"]);
}

const PLAIN: &str =
    "[machine.Desk]\ndefaults.\"dev.t\".k = 1\n\n[machine.Mini]\ndefaults.\"dev.t\".k = 2\n\n";

#[test]
fn a_rename_thrown_away_stays_away_when_both_sections_are_changed_later() {
    for copy in ["1", "4"] {
        let world = three_with(&format!("later-{copy}"), PLAIN);
        thrown_away(&world, "Desk", &[("Desk", "Old")]);
        let said = stopped(&world, "Desk", &APPLY);
        assert!(said.contains("the rename to"), "{said}");
        world.works(
            "Desk",
            &["machine", "rename", "Old", "Desk", "--follow", "--yes"],
        );
        world.works("Desk", &["set", "appearance", "dark", "true"]);
        world.works("Desk", &["commit", "--push"]);
        world.works("Boss", &["sync", "--no-status"]);
        let old = |k| format!("[machine.Old]\ndefaults.\"dev.t\".k = {k}");
        typed_in(&world, "Boss", &old(copy));
        world.works("Boss", &["commit", "--push"]);
        world.works("Desk", &["sync", "--no-status"]);
        agent_goes_on(&world, "Desk", "1");
        let desk = |k| format!("[machine.Desk]\ndefaults.\"dev.t\".k = {k}");
        for (from, to) in [(desk("1"), desk("5")), (old(copy), old("9"))] {
            edited(&world, "Boss", &from, &to);
            world.works("Boss", &["commit", "--push"]);
            world.works("Desk", &["sync", "--no-status"]);
            world.works("Desk", &APPLY);
            assert_eq!(value(&world, "Desk"), "5", "{copy}");
        }
    }
}

#[test]
fn a_mac_that_threw_its_rename_away_is_asked_when_only_the_new_name_is_left() {
    for settled in [false, true] {
        let world = three(&format!("only-new-{settled}"));
        thrown_away(&world, "Desk", &[("Desk", "Old")]);
        if settled {
            world.works(
                "Desk",
                &["machine", "rename", "Old", "Desk", "--follow", "--yes"],
            );
        }
        world.without_files_of("Boss", "Desk");
        world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
        typed_in(&world, "Boss", &format!("{NEW_OLD}4"));
        world.works("Boss", &["commit", "--push"]);
        runs_everything(&world, "Desk");
        assert_eq!(value(&world, "Desk"), "1", "{settled}");
        stopped(&world, "Desk", &APPLY);
        world.heimr("Desk", &["set", "appearance", "dark", "true"]);
        world.heimr("Desk", &["commit", "--push"]);
        assert!(!notes_at_origin(&world).contains(".heimr"));
    }
}

#[test]
fn a_swap_of_two_macs_with_the_same_settings_is_asked_about_once_it_is_thrown_away() {
    let same = PLAIN.replace("= 2", "= 1");
    for (n, sections) in [&same, "[machine.Desk]\n\n[machine.Mini]\n\n"]
        .iter()
        .enumerate()
    {
        let world = three_with(&format!("same-swap-{n}"), sections);
        for mac in ["Desk", "Mini"] {
            let own = format!("{BOSS}/files/machines/{mac}/.own");
            world.put(&own, &format!("of {mac}\n"));
        }
        world.works("Boss", &["commit", "--push"]);
        world.works("Desk", &["sync", "--no-status"]);
        world.works("Desk", &APPLY);
        let start = world.git(REPO, &["rev-parse", "HEAD"]);
        for (old, new) in DESK_AND_MINI_SWAPPED {
            let rename = ["machine", "rename", old, new, "--yes"];
            let (code, said) = world.heimr("Desk", &rename);
            if code != 0 {
                assert!(said.contains("run `heimr commit` first"), "{said}");
                world.works("Desk", &["commit"]);
                world.works("Desk", &rename);
            }
        }
        world.git(REPO, &["reset", "--quiet", "--hard", &start]);
        world.git(REPO, &["clean", "-fdq", "files"]);
        runs_everything(&world, "Desk");
        assert_eq!(world.read("Desk/.own"), "of Desk\n");
        let said = stopped(&world, "Desk", &APPLY);
        assert!(said.contains("the rename to"), "{said}");
    }
}

#[test]
fn a_name_handed_on_in_one_commit_never_gives_a_mac_the_section_of_another() {
    for by in ["Boss", "Mini"] {
        for removed in [true, false] {
            let world = three(&format!("handed-on-{by}-{removed}"));
            let repo = format!("{by}/.config/heimr/repo");
            if removed {
                world.without_files_of(by, "Desk");
                world.works(by, &["machine", "remove", "Desk", "--yes"]);
            } else {
                world.works(by, &["machine", "rename", "Desk", "Old", "--yes"]);
            }
            world.works(by, &["machine", "rename", "Mini", "Desk", "--yes"]);
            typed_in(&world, by, &section("Mini", 8));
            let before = world.git(&repo, &["status", "--short"]);
            let said = stopped(&world, by, &["commit", "--push"]);
            assert_eq!(world.git(&repo, &["status", "--short"]), before);
            keeps_the_rename_as_told(&world, &said);
            if by == "Mini" {
                let said = stopped(&world, "Mini", &["commit", "--push"]);
                assert!(said.contains("[machine.Desk] holds"), "{said}");
                let follow = ["machine", "rename", "Mini", "Desk", "--follow", "--yes"];
                world.works("Mini", &follow);
            }
            world.works(by, &["commit", "--push"]);
            assert!(notes_at_origin(&world).contains(".heimr"), "{by} {removed}");
            for (mac, k) in [("Mini", "2"), ("Desk", "1")] {
                runs_everything(&world, mac);
                assert_eq!(value(&world, mac), k, "{by} {removed}");
            }
        }
    }
}

fn keeps_the_rename_as_told(world: &World, said: &str) {
    let ways = said.split('`').filter(|way| way.starts_with("git "));
    let ways: Vec<&str> = ways
        .filter(|way| !way.ends_with(" stash pop") && !way.contains(" rm -q "))
        .collect();
    assert_eq!(ways.len(), 2, "{said}");
    for way in ways {
        world.git("", &way.split(' ').skip(1).collect::<Vec<_>>());
    }
}

#[test]
fn a_mac_that_threw_its_rename_away_never_gets_the_section_of_a_new_one() {
    for (case, k) in [("copy", "1"), ("other", "4"), ("removed", "4")] {
        for with_note in [false, true] {
            let world = three_with(&format!("never-new-{case}-{with_note}"), PLAIN);
            world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
            if with_note {
                world.git(REPO, &["reset", "--quiet"]);
            }
            world.git(REPO, &["reset", "--quiet", "--hard"]);
            if case == "removed" {
                world.without_files_of("Boss", "Desk");
                world.works("Boss", &["machine", "remove", "Desk", "--yes"]);
            }
            let old = |k| format!("[machine.Old]\ndefaults.\"dev.t\".k = {k}");
            typed_in(&world, "Boss", &old(k));
            world.works("Boss", &["commit", "--push"]);
            runs_everything(&world, "Desk");
            assert_eq!(value(&world, "Desk"), "1", "{case} {with_note}");
            edited(&world, "Boss", &old(k), &old("9"));
            world.works("Boss", &["commit", "--push"]);
            runs_everything(&world, "Desk");
            assert_eq!(value(&world, "Desk"), "1", "{case} {with_note}");
            let said = stopped(&world, "Desk", &APPLY);
            assert!(
                said.contains("changes nothing"),
                "{case} {with_note}: {said}"
            );
        }
    }
}

#[test]
fn a_rename_that_went_through_the_stash_is_published_with_its_note() {
    let world = three("stash-rebase");
    world.put(&format!("{BOSS}/README"), "x\n");
    world.git(BOSS, &["add", "README"]);
    world.git(BOSS, &["commit", "--quiet", "-m", "one"]);
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    world.git(BOSS, &["stash", "--quiet"]);
    let mini = "Mini/.config/heimr/repo";
    world.put(&format!("{mini}/OTHER"), "z\n");
    world.git(mini, &["add", "OTHER"]);
    world.git(mini, &["commit", "--quiet", "-m", "other"]);
    world.git(mini, &["push", "--quiet"]);
    world.git(BOSS, &["pull", "--quiet", "--rebase"]);
    world.works("Boss", &["set", "appearance", "dark", "true"]);
    world.works("Boss", &["commit", "--push"]);
    world.git(BOSS, &["stash", "pop", "--quiet"]);
    world.works("Boss", &["commit", "--push"]);
    assert!(notes_at_origin(&world).contains(".heimr"));
    world.works("Mini", &["sync", "--no-status"]);
    a_new_desk(&world, "Mini");
    runs_everything(&world, "Desk");
    assert_eq!(value(&world, "Desk"), "1");
    let said = stopped(&world, "Desk", &APPLY);
    assert!(said.contains("--keep"), "{said}");
}

#[test]
fn a_second_round_of_renames_thrown_away_does_not_count() {
    let rounds: [&[(&str, &str)]; 4] = [
        &[("Lab", "Mini"), ("Old", "Lab")],
        &[("Lab", "Mini"), ("Old", "Desk")],
        &[("Old", "Desk")],
        &[("Lab", "Mini")],
    ];
    for (n, back) in rounds.iter().enumerate() {
        for by in ["Desk", "Boss"] {
            let world = three(&format!("second-round-{n}-{by}"));
            let repo = format!("{by}/.config/heimr/repo");
            for (old, new) in [("Mini", "Lab"), ("Desk", "Old")] {
                world.works(by, &["machine", "rename", old, new, "--yes"]);
            }
            world.git(&repo, &["add", "--all"]);
            world.git(&repo, &["commit", "--quiet", "-m", "by hand"]);
            thrown_away(&world, by, back);
            world.heimr(by, &APPLY);
            assert_eq!(value(&world, "Desk"), "1", "{n} {by}");
            world.heimr(by, &["set", "appearance", "dark", "true"]);
            world.heimr(by, &["commit"]);
            world.heimr(by, &APPLY);
            assert_eq!(value(&world, "Desk"), "1", "{n} {by}");
            let there = world.git(&repo, &["ls-tree", "-r", "--name-only", "HEAD", ".heimr"]);
            assert_eq!(there.lines().count(), 2, "{n} {by}: {there}");
        }
    }
}

#[test]
fn a_rename_is_kept_while_only_its_files_are_taken_back() {
    let world = three("files-back");
    world.works("Boss", &["machine", "rename", "Desk", "Old", "--yes"]);
    let files = ["restore", "--staged", "--worktree", "files"];
    world.git(BOSS, &files);
    let said = stopped(&world, "Boss", &["commit"]);
    let told = "move files/machines/Desk/.own to files/machines/Old";
    assert!(said.contains(told), "{said}");
    let folder = world.dir.join(BOSS).join("files/machines");
    std::fs::create_dir_all(folder.join("Old")).unwrap();
    std::fs::rename(folder.join("Desk/.own"), folder.join("Old/.own")).unwrap();
    world.works("Boss", &["commit", "--push"]);
    let there = notes_at_origin(&world);
    assert!(there.contains(".heimr/renames/0001-"), "{there}");
    assert!(
        there.contains("files/machines/Old/.own") && !there.contains("machines/Desk"),
        "{there}"
    );
}

#[test]
fn a_rename_and_the_next_one_are_dropped_together() {
    let world = three("both-back");
    renamed(&world, &[("Desk", "Old"), ("Old", "Third")]);
    world.git(BOSS, &["reset", "--quiet", "--hard"]);
    renamed(&world, &[("Desk", "Lab")]);
    world.works("Boss", &["commit", "--push"]);
    let there = notes_at_origin(&world);
    assert_eq!(there.matches(".heimr/").count(), 1, "{there}");
    assert!(there.contains(".heimr/renames/0001-"), "{there}");
    world.works("Boss", &["machine", "rename", "Lab", "Third", "--yes"]);
    world.git(BOSS, &["reset", "--quiet", "--hard"]);
    world.works("Boss", &["set", "appearance", "dark", "true"]);
    world.works("Boss", &["commit", "--push"]);
    let there = notes_at_origin(&world);
    assert_eq!(there.matches(".heimr/").count(), 1, "{there}");
    let (_, said) = world.heimr("Desk", &["sync"]);
    assert!(said.contains("machine rename Desk Lab --follow"), "{said}");
}

#[test]
fn a_rename_waits_for_its_commit_before_it_could_look_taken_back() {
    let world = three("looks-back");
    renamed(&world, &[("Desk", "Old")]);
    let before = world.config("Boss");
    let add = ["machine", "add", "Desk", "--ssh", "me@new"];
    for change in [&add[..], &["machine", "remove", "Old", "--yes"]] {
        let said = stopped(&world, "Boss", change);
        assert!(said.contains("run `heimr commit` first"), "{said}");
        assert_eq!(world.config("Boss"), before);
    }
    world.works("Boss", &["commit"]);
    world.works("Boss", &add);
    world.without_files_of("Boss", "Old");
    world.works("Boss", &["machine", "remove", "Old", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = sync_is_held(&world, "Desk");
    assert!(said.contains("--keep"), "{said}");
    assert_eq!(value(&world, "Desk"), "1");
    let by_profile = with_a_profile("looks-back-too");
    by_profile.works("Boss", &["profile", "rename", "office", "work", "--yes"]);
    let remove = ["profile", "remove", "work", "--unassign", "--yes"];
    for change in [&remove[..], &["profile", "add", "office"]] {
        let said = stopped(&by_profile, "Boss", change);
        assert!(said.contains("run `heimr commit` first"), "{said}");
    }
}

#[test]
fn a_rename_from_the_other_side_of_an_open_merge_is_not_dropped() {
    let world = three("merge-open");
    let mini = "Mini/.config/heimr/repo";
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.without_files_of("Boss", "Old");
    world.works("Boss", &["machine", "remove", "Old", "--yes"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    world.works("Boss", &["commit", "--push"]);
    world.put(&format!("{mini}/README"), "more\n");
    world.git(mini, &["add", "README"]);
    world.git(mini, &["commit", "--quiet", "-m", "more"]);
    world.git(mini, &["fetch", "--quiet"]);
    world.git(mini, &["merge", "--quiet", "--no-commit", "origin/main"]);
    world.works("Mini", &["commit"]);
    let there = world.git(mini, &["ls-tree", "-r", "--name-only", "HEAD", ".heimr"]);
    assert!(there.contains(".heimr/renames/0001-"), "{there}");
}

#[test]
fn a_command_without_the_name_of_the_mac_does_not_end_its_wait_after_a_rename() {
    for first in [
        &["sync"][..],
        &["--machine", "Desk", "commit"],
        &["--machine", "Desk", "set", "appearance", "dark", "true"],
        &["--machine", "Desk", "files", "add", ".own", "--to", "here"],
        &["commit"],
        &["set", "appearance", "dark", "true"],
        &["apply", "--yes"],
    ] {
        let world = three(&format!("no-owner-{}", first.join("-")));
        forgets_whose_state_it_is(&world, "Desk");
        renamed(&world, &[("Desk", "Old")]);
        give_desk_away(&world);
        world.git(REPO, &["pull", "--quiet", "--ff-only"]);
        world.put("Desk/name", "somebodys-mac");
        world.heimr("Desk", first);
        let apply = [&["--machine", "Desk"][..], &APPLY].concat();
        let said = stopped(&world, "Desk", &apply);
        assert!(said.contains("changes nothing"), "{first:?}: {said}");
        names_both(&said);
        assert_eq!(value(&world, "Desk"), "1", "{first:?}");
    }
}

#[test]
fn a_mac_that_is_told_its_name_commits_files_for_a_name_given_away() {
    let config = OFFICE.replace("[machine.Boss]\n", "[machine.Boss]\ncontrol = true\n");
    for by_variable in [false, true] {
        let name = format!("told-{by_variable}");
        let world = World::new(
            &name,
            &format!("{config}\n{MANAGE}"),
            &["Boss", "Desk", "Mini"],
        );
        world.works("Mini", &["machine", "rename", "Desk", "Old", "--yes"]);
        world.works("Mini", &["commit"]);
        world.works("Mini", &["machine", "add", "Desk", "--ssh", "me@new"]);
        world.works("Mini", &["commit", "--push"]);
        world.put("Boss/name", "somebodys-mac");
        let boss = |args: &[&str]| {
            let mut run = world.command("Boss", env!("CARGO_BIN_EXE_heimr"));
            match by_variable {
                true => run.env("HEIMR_MACHINE", "Boss"),
                false => run.args(["--machine", "Boss"]),
            };
            let out = run.args(args).stdin(Stdio::null()).output().unwrap();
            assert!(out.status.success(), "{args:?}: {}", text(&out));
        };
        boss(&["sync", "--no-status"]);
        for file in ["one", "two"] {
            let file = format!("{BOSS}/files/machines/Desk/.{file}");
            world.put(&file, "x\n");
            boss(&["commit"]);
        }
        assert_eq!(world.git(BOSS, &["status", "--short"]), "");
    }
}

#[test]
fn a_damaged_state_is_named_once() {
    let world = office_given_away("damaged");
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let folder = world.dir.join("Desk/Library/Application Support/heimr");
    for file in std::fs::read_dir(folder).unwrap().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if name.starts_with("state-") && name.ends_with(".json") {
            std::fs::write(file.path(), "{ broken").unwrap();
        }
    }
    for args in [&["commit"][..], &["sync", "--no-status"], &APPLY] {
        let said = stopped(&world, "Desk", args);
        let named = said.matches("cannot parse state file").count();
        assert_eq!(named, 1, "{args:?}: {said}");
    }
}

#[test]
fn a_note_that_is_no_plain_file_moves_no_number() {
    let world = three("odd-notes");
    for number in ["0900", "1800"] {
        let file = format!("{BOSS}/.heimr/renames/{number}-0123456789ab.toml");
        world.put(
            &file,
            "group = \"machine\"\nfrom = \"Gone\"\nto = \"Away\"\n",
        );
        let exec = std::fs::Permissions::from_mode(0o755);
        std::fs::set_permissions(world.dir.join(&file), exec).unwrap();
    }
    std::fs::create_dir_all(
        world
            .dir
            .join(BOSS)
            .join(".heimr/renames/0901-0123456789ab.toml"),
    )
    .unwrap();
    world.git(BOSS, &["add", ".heimr"]);
    world.git(BOSS, &["commit", "--quiet", "-m", "notes"]);
    renamed(&world, &[("Desk", "Old")]);
    give_desk_away(&world);
    let notes = world.git(BOSS, &["ls-files", ".heimr"]);
    assert!(notes.contains("renames/0001-"), "{notes}");
    names_both(&sync_is_held(&world, "Desk"));
}

fn both_rename_the_office(name: &str) -> World {
    let world = plain_macs(name, OFFICE, &["Boss", "Desk", "Mini"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["set", "appearance", "dark", "true"]);
    world.works("Desk", &["commit"]);
    world.works("Desk", &rename);
    world.works("Desk", &["commit", "--push"]);
    let notes = world.git(REPO, &["ls-files", ".heimr"]);
    assert_eq!(notes.lines().count(), 2, "{notes}");
    world
}

#[test]
fn the_same_rename_made_on_two_macs_moves_the_files_of_a_third() {
    let world = both_rename_the_office("both-office");
    let mini = "Mini/.config/heimr/repo";
    world.put(&format!("{mini}/files/profiles/office/.mine"), "mine\n");
    world.works("Mini", &["commit"]);
    let said = world.works("Mini", &["sync", "--no-status"]);
    assert_eq!(said.matches("was renamed to").count(), 1, "{said}");
    let files = world.git(mini, &["ls-files", "files/profiles"]);
    assert_eq!(files.trim(), "files/profiles/work/.mine");
}

#[test]
fn a_name_given_away_after_two_macs_made_the_same_rename_is_asked_about() {
    let world = both_rename_the_office("both-again");
    world.works("Boss", &["sync", "--no-status"]);
    world.works("Boss", &["profile", "remove", "work", "--yes"]);
    world.works("Boss", &["profile", "add", "office"]);
    world.works("Boss", &["commit"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Boss", &rename);
    world.works("Boss", &["commit", "--push"]);
    let mini = "Mini/.config/heimr/repo";
    world.put(&format!("{mini}/files/profiles/office/.mine"), "mine\n");
    world.works("Mini", &["commit"]);
    let said = stopped(&world, "Mini", &["sync", "--no-status"]);
    assert!(said.contains(CANNOT_TELL), "{said}");
    let files = world.git(mini, &["ls-files", "files/profiles"]);
    assert_eq!(files.trim(), "files/profiles/office/.mine");
}

fn old_goes(world: &World, back: &dyn Fn(&World)) {
    private_of_desk(world);
    renamed(world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    edited(world, "Boss", "[machine.Old]\nssh = \"me@desk\"\n", "");
    world.works("Boss", &["commit"]);
    back(world);
    world.git(BOSS, &["push", "--quiet"]);
}

#[test]
fn a_section_that_was_removed_and_brought_back_as_it_was_takes_nothing() {
    let world = plain_macs("back-again", OFFICE, &["Boss", "Desk"]);
    old_goes(&world, &|world| {
        world.git(BOSS, &["revert", "--no-edit", "HEAD"]);
    });
    takes_nothing(&world, "and [machine.Old] was taken out since");
}

#[test]
fn a_section_removed_only_on_a_side_branch_takes_nothing() {
    for kept_here in [true, false] {
        let name = format!("side-{kept_here}");
        let world = plain_macs(&name, OFFICE, &["Boss", "Desk"]);
        private_of_desk(&world);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        world.git(BOSS, &["switch", "--quiet", "-c", "side"]);
        let old = "[machine.Old]\nssh = \"me@desk\"\n";
        if kept_here {
            edited(&world, "Boss", old, "");
        }
        world.git(BOSS, &["commit", "--quiet", "--allow-empty", "-am", "side"]);
        world.git(BOSS, &["switch", "--quiet", "main"]);
        if !kept_here {
            edited(&world, "Boss", old, "");
        }
        world.git(BOSS, &["commit", "--quiet", "--allow-empty", "-am", "main"]);
        let merge = ["merge", "--quiet", "-s", "ours", "--no-edit", "side"];
        world.git(BOSS, &merge);
        if !kept_here {
            world.git(BOSS, &["checkout", "--quiet", "side", "--", "heimr.toml"]);
            let amend = ["commit", "--quiet", "--amend", "--no-edit"];
            world.git(BOSS, &amend);
        }
        world.git(BOSS, &["push", "--quiet"]);
        takes_nothing(&world, "and [machine.Old] was taken out since");
    }
}

fn takes_nothing(world: &World, why: &str) {
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(world, "Desk", &["sync", "--no-status"]);
    assert!(said.contains(why), "{said}");
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
}

#[test]
fn changes_that_heimr_leaves_alone_are_put_in_by_hand_as_told() {
    let world = plain_macs("by-hand", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    give_desk_away(&world);
    let before = world.git(REPO, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Desk", &["sync", "--no-status"]);
    let told = "[machine.Desk] was renamed to [machine.Old] on origin/main, and there was a [machine.Desk] again since";
    assert!(said.contains(told), "{said}");
    assert!(said.contains(CANNOT_TELL), "{said}");
    assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), before);
    let ways: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let [keep, reset, diff, publish] = ways[..] else {
        panic!("{ways:?}");
    };
    let git = |way: &str| world.git("", &way.split(' ').skip(1).collect::<Vec<_>>());
    git(keep);
    git(reset);
    let changed = git(diff);
    assert!(changed.contains("files/machines/Desk/.newrc"), "{changed}");
    assert!(changed.contains("+profiles = [\"office\"]"), "{changed}");
    assert!(!changed.contains("me@new"), "{changed}");
    world.works("Desk", &FOLLOW);
    own_file(&world);
    let args: Vec<&str> = publish.split(' ').skip(1).collect();
    world.works("Desk", &args);
    pushed_as(&world, "Old");
}

#[test]
fn a_rename_that_came_with_other_changes_in_one_commit_takes_nothing() {
    let to_mini: &[(&str, &str)] = &[("Desk", "Lab"), ("Lab", "Mini")];
    for (case, gone, renames) in [
        ("value", "", &[("Desk", "Old")][..]),
        ("file", "", &[("Desk", "Old")][..]),
        ("mini", "[machine.Mini]\nssh = \"me@mini\"\n", to_mini),
        (
            "desk",
            "[machine.Desk]\nssh = \"me@desk\"\n",
            &[("Mini", "Desk")][..],
        ),
    ] {
        let world = plain_macs(&format!("more-{case}"), OFFICE, &["Boss", "Desk"]);
        private_of_desk(&world);
        if case == "mini" {
            world.git(REPO, &["reset", "--quiet", "--hard", "origin/main"]);
            world.put(&format!("{REPO}/files/machines/Mini/.x"), "for mini\n");
            world.works("Desk", &["commit"]);
        }
        if !gone.is_empty() {
            edited(&world, "Boss", gone, "");
        }
        if case == "desk" {
            let folder = world.dir.join(BOSS).join("files/machines/Desk");
            std::fs::remove_dir_all(folder).unwrap();
        }
        renamed(&world, renames);
        match case {
            "value" => edited(&world, "Boss", "me@desk", "me@fresh"),
            "file" => world.put(&format!("{BOSS}/files/machines/Old/.own"), "another\n"),
            _ => {}
        }
        world.works("Boss", &["commit", "--push"]);
        takes_nothing(&world, "in a commit that changed more than the name");
    }
}

#[test]
fn commits_that_give_a_name_away_are_not_joined_into_one() {
    let world = plain_macs("no-joining", OFFICE, &["Boss", "Desk", "Mini"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "-c", "side", "HEAD~1"]);
    edited(&world, "Boss", "me@mini", "you@mini");
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "main"]);
    world.git(BOSS, &["merge", "--quiet", "--no-edit", "side"]);
    let mini = "Mini/.config/heimr/repo";
    let config = world.config("Mini");
    let config = config.replace(
        "[machine.Boss]\n",
        "[machine.Boss]\nprofiles = [\"office\"]\n",
    );
    world.put(&format!("{mini}/heimr.toml"), &config);
    world.works("Mini", &["commit", "--push"]);
    let before = world.git(BOSS, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Boss", &["commit", "--push"]);
    let told = "by this Mac's commits, and there was a [machine.Desk] again since. Combining with origin/main would make one commit of both";
    assert!(said.contains(told), "{said}");
    assert_eq!(world.git(BOSS, &["rev-parse", "HEAD"]), before);
    let ways: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let [merge, _, publish] = ways[..] else {
        panic!("{ways:?}");
    };
    world.git("", &merge.split(' ').skip(1).collect::<Vec<_>>());
    world.works("Boss", &publish.split(' ').skip(1).collect::<Vec<_>>());
    let now = |repo: &str, rev: &str| world.git(repo, &["rev-parse", rev]);
    assert_eq!(now(BOSS, "HEAD"), now("origin.git", "main"));
    assert_eq!(now(BOSS, "HEAD^1"), before);
}

#[test]
fn a_conflict_in_the_merge_that_heimr_names_is_settled_as_told() {
    let world = plain_macs("merge-as-told", OFFICE, &["Boss", "Mini"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "-c", "side", "HEAD~1"]);
    edited(&world, "Boss", "me@mini", "you@mini");
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "main"]);
    world.git(BOSS, &["merge", "--quiet", "--no-edit", "side"]);
    let mini = "[machine.Mini]\n";
    for (mac, note) in [("Boss", "one"), ("Mini", "two")] {
        edited(&world, mac, mini, &format!("# {note}\n{mini}"));
        world.works(mac, &["commit"]);
    }
    world.works("Mini", &["commit", "--push"]);
    let said = stopped(&world, "Boss", &["commit", "--push"]);
    let told = "if it ends in a conflict, edit what Git marked";
    assert!(said.contains(told), "{said}");
    let ways: Vec<&str> = said.split('`').skip(1).step_by(2).collect();
    let [merge, add, publish] = ways[..] else {
        panic!("{ways:?}");
    };
    let merged = world
        .command("Boss", "/bin/sh")
        .args(["-c", merge])
        .output();
    assert_eq!(merged.unwrap().status.code(), Some(1));
    let config = world.config("Boss");
    let start = config.find("<<<<<<<").unwrap();
    let end = config.find(">>>>>>>").unwrap();
    let end = end + config[end..].find('\n').unwrap() + 1;
    let settled = "# all\n";
    let config = format!("{}{settled}{}", &config[..start], &config[end..]);
    world.put(&format!("{BOSS}/heimr.toml"), &config);
    world.git("", &add.split(' ').skip(1).collect::<Vec<_>>());
    world.works("Boss", &publish.split(' ').skip(1).collect::<Vec<_>>());
    let now = |repo: &str, rev: &str| world.git(repo, &["rev-parse", rev]);
    assert_eq!(now(BOSS, "HEAD"), now("origin.git", "main"));
    assert!(world.config("Boss").contains("# all\n[machine.Mini]"));
}

#[test]
fn init_under_the_old_name_of_a_renamed_mac_names_the_way_to_its_section() {
    for given_away in [false, true] {
        let world = three(&format!("wiped-{given_away}"));
        renamed(&world, &[("Desk", "Old")]);
        if given_away {
            give_desk_away(&world);
        }
        world.works("Boss", &["commit", "--push"]);
        for gone in ["Desk/Library", "Desk/.config"] {
            std::fs::remove_dir_all(world.dir.join(gone)).unwrap();
        }
        let said = words(&world.works("Desk", &["init", &world.at("origin.git")]));
        let follow = "heimr machine rename Desk Old --follow only if this Mac is the one that is called Old now";
        assert!(said.contains(follow), "{said}");
        let remove = "heimr machine remove Desk";
        assert_eq!(said.contains(remove), !given_away, "{said}");
        world.works("Desk", &FOLLOW);
        if !given_away {
            world.works("Desk", &["machine", "remove", "Desk", "--yes"]);
            assert_eq!(world.config("Desk"), world.config("Boss"));
        }
        world.works("Desk", &APPLY);
        assert_eq!(value(&world, "Desk"), "1");
        world.put("New/name", "New");
        let said = world.works("New", &["init", &world.at("origin.git")]);
        assert!(!said.contains("--follow"), "{said}");
    }
}

#[test]
fn a_mac_that_has_its_old_name_again_is_not_told_to_follow_itself() {
    for has_record in [true, false] {
        let world = three(&format!("itself-{has_record}"));
        if !has_record {
            forgets_whose_state_it_is(&world, "Desk");
        }
        renamed(&world, &[("Desk", "Lab"), ("Lab", "Desk")]);
        world.works("Boss", &["commit", "--push"]);
        world.git(REPO, &["pull", "--quiet"]);
        let follow = ["machine", "rename", "Desk", "Lab", "--follow", "--yes"];
        let said = stopped(&world, "Desk", &follow);
        assert!(said.contains("Desk has its old name again"), "{said}");
        assert!(!said.contains("rename Desk Desk"), "{said}");
        let keep = "machine rename Desk Lab --keep";
        assert_eq!(said.contains(keep), !has_record, "{said}");
        if !has_record {
            world.works("Desk", &keep.split(' ').collect::<Vec<_>>());
        }
        world.works("Desk", &APPLY);
    }
}

#[test]
fn a_rename_says_to_commit_it_on_its_own() {
    let world = with_a_profile("on-its-own");
    for (group, old, new) in [("machine", "Desk", "Old"), ("profile", "office", "work")] {
        let said = world.works("Boss", &[group, "rename", old, new, "--yes"]);
        let told = "publishes the new name; do that before the section is changed again";
        assert!(words(&said).contains(told), "{said}");
    }
}

#[test]
fn a_mac_without_a_section_sees_every_name_it_may_have_now() {
    let world = three("two-ends");
    let shared = "[profile.office]\n\n[defaults.\"dev.t\"]\nz = 5\n\n[automation]";
    edited(&world, "Boss", "[automation]", shared);
    world.works("Boss", &["machine", "add", "Spare", "--ssh", "me@spare"]);
    world.works("Boss", &["commit", "--push"]);
    world.git("Mini/.config/heimr/repo", &["pull", "--quiet"]);
    let names = [
        ("machine", "Mini", "Lab"),
        ("profile", "office", "work"),
        ("machine", "Lab", "Mini"),
    ];
    for (group, old, new) in names {
        world.works("Boss", &[group, "rename", old, new, "--yes"]);
    }
    world.works("Boss", &["commit", "--push"]);
    for (old, new) in [
        ("Desk", "Old"),
        ("Old", "Lab"),
        ("Spare", "Other"),
        ("Lab", "Old"),
    ] {
        world.works("Mini", &["machine", "rename", old, new, "--yes"]);
    }
    world.works("Mini", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet"]);
    let ways = ["Mini", "Old"].map(|name| format!("heimr machine rename Desk {name} --follow"));
    let each = "`heimr machine rename Desk Mini --follow` if this Mac is Mini, or `heimr machine rename Desk Old --follow` if this Mac is Old";
    let hint = "--follow\" if this Mac is Old; heimr apply changes nothing before that";
    let order = "run the first one if this Mac is Mini, or the second one if this Mac is Old";
    let set = ["set", "appearance", "dark", "true"];
    let commands = [
        (&["sync", "--no-status"][..], each),
        (&["status"], hint),
        (&APPLY, each),
        (&set, order),
    ];
    for (command, told) in commands {
        let (_, said) = world.heimr("Desk", command);
        let said = words(&said);
        for way in &ways {
            assert!(said.contains(way), "{command:?}: {said}");
        }
        assert!(said.contains(told), "{command:?}: {said}");
    }
    world.works("Desk", &FOLLOW);
    world.works("Desk", &APPLY);
    assert_eq!(value(&world, "Desk"), "1");
}

#[test]
fn commits_that_give_a_name_away_do_not_move_to_another_new_name() {
    let world = plain_macs("no-carrying", OFFICE, &["Boss", "Mini"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    edited(&world, "Boss", "me@mini", "you@mini");
    world.works("Boss", &["commit"]);
    let rename = ["machine", "rename", "Mini", "Lab", "--yes"];
    world.works("Mini", &rename);
    world.works("Mini", &["commit", "--push"]);
    let before = world.git(BOSS, &["rev-parse", "HEAD"]);
    let said = stopped(&world, "Boss", &["commit", "--push"]);
    let told = "Combining with origin/main would make one commit of both";
    assert!(said.contains(told), "{said}");
    assert!(said.contains("branch heimr-kept-"), "{said}");
    assert_eq!(world.git(BOSS, &["rev-parse", "HEAD"]), before);
}

#[test]
fn a_name_that_both_sides_gave_to_a_new_mac_and_renamed_is_not_joined() {
    for by_rename in [true, false] {
        let world = plain_macs(&format!("both-new-{by_rename}"), OFFICE, &["Boss", "Desk"]);
        if by_rename {
            renamed(&world, &[("Mini", "Old")]);
        } else {
            world.works("Boss", &["machine", "add", "Old", "--ssh", "me@one"]);
        }
        world.works("Boss", &["commit", "--push"]);
        world.works("Desk", &["machine", "add", "Old", "--ssh", "me@two"]);
        world.works("Desk", &["commit"]);
        world.works("Desk", &["machine", "rename", "Old", "Lab", "--yes"]);
        world.works("Desk", &["commit"]);
        takes_nothing(&world, "on the other side already");
    }
}

#[test]
fn a_new_dotfile_of_a_profile_that_got_its_name_back_is_committed() {
    let world = with_a_profile("office-back");
    for (old, new) in [("office", "work"), ("work", "office")] {
        world.works("Boss", &["profile", "rename", old, new, "--yes"]);
        world.works("Boss", &["commit", "--push"]);
    }
    let file = "files/profiles/office/.newrc";
    world.put(&format!("{REPO}/{file}"), "private\n");
    world.works("Desk", &["sync", "--no-status"]);
    world.works("Desk", &["commit", "--push"]);
    let files = world.git("origin.git", &["ls-tree", "-r", "--name-only", "main"]);
    assert!(files.contains(file), "{files}");
}

#[test]
fn a_file_that_git_pulls_in_under_a_name_renamed_here_stops_the_commit() {
    let world = with_a_profile("pulled");
    let own = "Boss/.config/heimr/repo/files/profiles/office";
    world.put(&format!("{own}/.own"), "own\n");
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Desk", &rename);
    world.put(&format!("{own}/.newrc"), "private\n");
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let said = stopped(&world, "Desk", &["commit"]);
    let told = "move files/profiles/office/.newrc to files/profiles/work";
    assert!(said.contains(told), "{said}");
    let from = world.dir.join(REPO).join("files/profiles/office/.newrc");
    let to = world.dir.join(REPO).join("files/profiles/work/.newrc");
    std::fs::rename(from, to).unwrap();
    world.works("Desk", &["commit"]);
    let files = world.git(REPO, &["ls-tree", "-r", "--name-only", "HEAD", "files"]);
    assert!(files.contains("files/profiles/work/.newrc"), "{files}");
    assert!(!files.contains("files/profiles/office/.newrc"), "{files}");
}

#[test]
fn a_dotfile_written_anew_for_the_old_name_does_not_stop_a_commit_with_the_rename() {
    let world = with_a_profile("written-anew");
    let files = format!("{REPO}/files/profiles");
    world.put(&format!("{files}/office/.newrc"), "private\n");
    world.works("Desk", &["commit", "--push"]);
    let rename = ["profile", "rename", "office", "work", "--yes"];
    world.works("Desk", &rename);
    std::fs::remove_file(world.dir.join(format!("{files}/work/.newrc"))).unwrap();
    world.works("Desk", &["commit"]);
    world.works("Desk", &["profile", "add", "office"]);
    world.put(&format!("{files}/office/.newrc"), "for the new one\n");
    world.works("Desk", &["commit"]);
    let known = world.git(REPO, &["show", "HEAD:files/profiles/office/.newrc"]);
    assert_eq!(known, "for the new one");
}

#[test]
fn a_section_is_not_renamed_while_files_under_its_name_are_in_doubt() {
    for group in ["machine", "profile"] {
        for pulled in [true, false] {
            let name = format!("doubt-moves-{group}-{pulled}");
            let sections = format!("[{group}.office]\n\n[{group}.shop]\nappearance.dark = true\n\n[machine.Boss]\n\n[machine.Desk]\n");
            let world = plain_macs(&name, &sections, &["Boss", "Desk"]);
            let file = format!("files/{group}s/office/.newrc");
            if pulled {
                world.works("Desk", &[group, "rename", "office", "work", "--yes"]);
                world.works("Desk", &[group, "rename", "shop", "office", "--yes"]);
                world.put(&format!("{BOSS}/{file}"), "private\n");
                world.works("Boss", &["commit", "--push"]);
            } else {
                world.works("Boss", &[group, "rename", "office", "work", "--yes"]);
                world.works("Boss", &["commit"]);
                world.works("Boss", &[group, "add", "office"]);
                world.works("Boss", &["commit", "--push"]);
                world.put(&format!("{REPO}/{file}"), "private\n");
            }
            world.git(REPO, &["pull", "--quiet", "--ff-only"]);
            let again = [group, "rename", "office", "home", "--yes"];
            let said = stopped(&world, "Desk", &again);
            assert!(said.contains(&file), "{name}: {said}");
            assert!(said.contains("nothing was changed"), "{name}: {said}");
            assert_eq!(world.read(&format!("{REPO}/{file}")), "private\n");
            let to = format!("{REPO}/files/{group}s/work/.newrc");
            world.put(&to, "private\n");
            std::fs::remove_file(world.dir.join(REPO).join(&file)).unwrap();
            world.works("Desk", &again);
            assert_eq!(world.read(&to), "private\n");
        }
    }
}

const CANNOT_TELL: &str =
    "so heimr cannot determine where the changes on the other side belong and left everything unchanged, including the local commits";

#[test]
fn a_name_that_went_to_another_mac_after_a_removal_takes_nothing() {
    let another = |ssh: &'static str| {
        move |world: &World| {
            edited(
                world,
                "Boss",
                "[machine.Mini]",
                &format!("[machine.Old]\n{ssh}\n[machine.Mini]"),
            );
            world.works("Boss", &["commit"]);
        }
    };
    let world = plain_macs("another-old", OFFICE, &["Boss", "Desk"]);
    old_goes(&world, &another("ssh = \"me@fresh\"\n"));
    takes_nothing(&world, CANNOT_TELL);
    let world = plain_macs("mini-old", OFFICE, &["Boss", "Desk"]);
    old_goes(&world, &|world| {
        renamed(world, &[("Mini", "Old")]);
        world.works("Boss", &["commit"]);
    });
    takes_nothing(&world, CANNOT_TELL);
    let world = plain_macs("desk-old", OFFICE, &["Boss", "Desk"]);
    old_goes(&world, &|world| {
        give_desk_away(world);
        without_the_files_of_old(world);
        renamed(world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
    });
    takes_nothing(&world, CANNOT_TELL);
}

fn without_the_files_of_old(world: &World) {
    let old = world.dir.join(BOSS).join("files/machines/Old");
    std::fs::remove_dir_all(old).unwrap();
}

#[test]
fn a_new_mac_that_takes_both_names_in_turn_is_not_the_renamed_one() {
    for first_commit in [true, false] {
        let world = plain_macs(
            &format!("in-turn-{first_commit}"),
            OFFICE,
            &["Boss", "Desk"],
        );
        old_goes(&world, &|world| {
            without_the_files_of_old(world);
            world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@desk"]);
            if first_commit {
                world.works("Boss", &["commit"]);
            }
            renamed(world, &[("Desk", "Old")]);
            world.works("Boss", &["commit"]);
        });
        takes_nothing(&world, CANNOT_TELL);
    }
    let world = plain_macs("like-mini", OFFICE, &["Boss", "Desk"]);
    old_goes(&world, &|world| {
        without_the_files_of_old(world);
        edited(world, "Boss", "me@mini", "me@desk");
        world.works("Boss", &["commit"]);
        renamed(world, &[("Mini", "Old")]);
        world.works("Boss", &["commit"]);
    });
    takes_nothing(&world, CANNOT_TELL);
    let world = plain_macs("at-once", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@fresh"]);
    world.works("Boss", &["commit"]);
    edited(&world, "Boss", "[machine.Old]\nssh = \"me@desk\"\n", "");
    without_the_files_of_old(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit", "--push"]);
    takes_nothing(&world, CANNOT_TELL);
}

#[test]
fn a_merge_that_drops_what_a_side_branch_did_to_a_name_takes_nothing() {
    let world = plain_macs("side-dropped", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    let kept = world.config("Boss");
    world.git(BOSS, &["switch", "--quiet", "-c", "side"]);
    edited(&world, "Boss", "[machine.Old]\nssh = \"me@desk\"\n", "");
    world.works("Boss", &["commit"]);
    edited(
        &world,
        "Boss",
        "[machine.Mini]",
        "[machine.Old]\nssh = \"me@fresh\"\n\n[machine.Mini]",
    );
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "main"]);
    let more = ["commit", "--quiet", "--allow-empty", "-m", "more"];
    world.git(BOSS, &more);
    let merge = ["merge", "--quiet", "-s", "ours", "--no-commit", "side"];
    world.git(BOSS, &merge);
    world.put(&format!("{BOSS}/heimr.toml"), &format!("# both\n{kept}"));
    world.git(BOSS, &["commit", "--quiet", "-am", "both"]);
    world.git(BOSS, &["push", "--quiet"]);
    takes_nothing(&world, "and [machine.Old] was taken out since");
}

#[test]
fn an_empty_section_that_comes_back_proves_nothing() {
    let config = OFFICE.replace("[machine.Desk]\nssh = \"me@desk\"\n", "[machine.Desk]\n");
    let world = plain_macs("empty-back", &config, &["Boss", "Desk"]);
    own_file(&world);
    world.works("Desk", &["commit"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    edited(&world, "Boss", "[machine.Old]\n", "");
    world.works("Boss", &["commit"]);
    edited(
        &world,
        "Boss",
        "[machine.Mini]",
        "[machine.Old]\n\n[machine.Mini]",
    );
    world.works("Boss", &["commit", "--push"]);
    takes_nothing(&world, CANNOT_TELL);
}

#[test]
fn a_new_mac_with_the_same_content_does_not_undo_a_rename() {
    for content in ["", "profiles = [\"office\"]\n"] {
        let desk = format!("[machine.Desk]\n{content}");
        let config = OFFICE.replace("[machine.Desk]\nssh = \"me@desk\"\n", &desk);
        let name = format!("same-content-{}", content.len());
        let world = plain_macs(&name, &config, &["Boss", "Desk"]);
        own_file(&world);
        world.works("Desk", &["commit"]);
        renamed(&world, &[("Desk", "Old")]);
        world.works("Boss", &["commit"]);
        world.works("Boss", &["machine", "add", "Desk"]);
        edited(&world, "Boss", "[machine.Desk]\n", &desk);
        world.works("Boss", &["commit"]);
        edited(&world, "Boss", &format!("[machine.Old]\n{content}"), "");
        world.works("Boss", &["commit", "--push"]);
        takes_nothing(&world, CANNOT_TELL);
    }
}

#[test]
fn a_rename_merged_from_a_side_branch_is_followed_there() {
    let world = plain_macs("side-rename", OFFICE, &["Boss", "Desk"]);
    private_of_desk(&world);
    world.git(BOSS, &["switch", "--quiet", "-c", "side"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    edited(&world, "Boss", "[machine.Old]\nssh = \"me@desk\"\n", "");
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Old", "--ssh", "me@fresh"]);
    world.works("Boss", &["commit"]);
    world.git(BOSS, &["switch", "--quiet", "main"]);
    let merge = ["merge", "--quiet", "--no-ff", "--no-edit", "side"];
    world.git(BOSS, &merge);
    world.git(BOSS, &["push", "--quiet"]);
    takes_nothing(&world, CANNOT_TELL);
}

#[test]
fn a_long_history_after_a_rename_costs_no_more_questions_to_git() {
    let world = plain_macs("long", OFFICE, &["Boss", "Desk"]);
    renamed(&world, &[("Desk", "Old")]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk", "--ssh", "me@new"]);
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    let asked = || {
        let (_, said) = world.heimr("Desk", &["--verbose", "status"]);
        assert!(said.contains("--follow"), "{said}");
        said.matches("  git -C").count()
    };
    let before = asked();
    for n in 0..20 {
        let line = format!("# {n}\n[manage]\n");
        edited(&world, "Boss", "[manage]\n", &line);
        world.git(BOSS, &["commit", "--quiet", "-am", "more"]);
    }
    world.git(BOSS, &["push", "--quiet"]);
    world.git(REPO, &["pull", "--quiet", "--ff-only"]);
    assert_eq!(asked(), before);
}

#[test]
fn a_last_report_heimr_cannot_read_is_not_taken_for_one_that_says_nothing() {
    let world = two_controlled("unread-last");
    world.with_a_deploy_key();
    world.works("Desk", &["remote", "off"]);
    world.boss_has_no_files_of("Desk");
    world.put("away", "");
    let unread = "heimr could not read the last report of Desk, so it cannot determine whether remote control is off there or which heimr runs there: git fetch of the reports from origin failed: ssh: connect to host github.com port 22: Connection refused";
    let said = world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert!(said.contains(unread), "{said}");
    world.works("Boss", &["machine", "rename", "Studio", "Desk", "--yes"]);
    world.works("Boss", &["commit"]);
    let said = world.removes(&["Desk"], 1);
    assert!(said.contains(unread), "{said}");
    assert!(!said.contains("has not said"), "{said}");
}

const KEEPS: &str = "heimr machine rename 'Pult 2' Desk --follow";
const TAKES: &str = "heimr machine rename Desk 'Pult 2'";
const CALLED: &str = "Pult 2 now, and heimr knows it as Desk";

#[test]
fn a_new_computer_name_shows_on_both_macs_until_the_section_has_it() {
    let world = two_controlled("new-computer");
    let before = world.config("Desk");
    world.put("Desk/name", "Pult 2");
    for _ in 0..2 {
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 1, "{said}");
        assert!(words(&said).contains(CALLED), "{said}");
    }
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
    let (code, said) = world.heimr("Boss", &["fleet", "status"]);
    assert_eq!(code, 1, "{said}");
    let told = format!("macOS calls the agent's Mac {CALLED}; run `{TAKES}` there if it is Pult 2, or `{KEEPS}` if it is Desk");
    assert!(words(&said).contains(&told), "{said}");
    for args in [&["apply", "--yes"][..], &["status"], &["sync"]] {
        let (code, said) = world.heimr("Desk", args);
        assert_eq!(code, 1, "{said}");
        let said = words(&said);
        let told = format!("macOS calls this Mac {CALLED}");
        assert!(said.contains(&told), "{said}");
        assert!(said.contains(KEEPS) && said.contains(TAKES), "{said}");
        assert!(!said.contains("--machine Boss"), "{said}");
    }
    let (_, said) = world.heimr("Desk", &["doctor", "--remote"]);
    let said = words(&said);
    assert!(said.contains(CALLED) && said.contains(TAKES), "{said}");
    assert!(!said.contains("The agent runs as"), "{said}");
    assert_eq!(world.config("Desk"), before);
    world.works("Desk", &["machine", "rename", "Desk", "Pult 2", "--yes"]);
    world.works("Desk", &["status"]);
    world.works("Desk", &["commit", "--push"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    world.works("Boss", &["sync"]);
    world.works("Boss", &["machine", "rename", "Desk", "Pult 2", "--yes"]);
    let said = world.works("Boss", &["fleet", "status"]);
    assert!(said.contains("Pult 2 settings"), "{said}");
}

#[test]
fn a_mac_with_a_new_computer_name_can_stay_who_it_is() {
    let world = two_controlled("new-remains");
    let before = world.config("Desk");
    world.put("Desk/name", "Pult 2");
    assert_eq!(world.agent_runs("Desk").0, 1);
    let keep = ["machine", "rename", "Pult 2", "Desk", "--follow", "--yes"];
    let said = world.works("Desk", &keep);
    assert!(
        !said.contains("on the one that controls this Mac"),
        "{said}"
    );
    let said = world.works("Desk", &["status"]);
    assert!(said.contains("in sync on Desk"), "{said}");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    world.works("Boss", &["fleet", "status"]);
    assert_eq!(world.config("Desk"), before);
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
}

#[test]
fn a_mac_that_gets_its_computer_name_back_goes_on() {
    let world = two_controlled("new-back");
    for name in ["Pult 2", "Pult 3", "Mini", "Desk"] {
        world.put("Desk/name", name);
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, i32::from(name != "Desk"), "{said}");
        let told = format!("{name} now, and heimr knows it as Desk");
        assert_eq!(words(&said).contains(&told), name != "Desk", "{said}");
    }
    world.works("Boss", &["fleet", "status"]);
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
}

#[test]
fn a_mac_that_gets_the_computer_name_of_another_takes_nothing_of_it() {
    let world = two_controlled("new-another");
    let list = world.config("Boss");
    let list = list.replace("[machine.Mini]", "[machine.Mini]\nssh = \"me@mini\"");
    world.put("Boss/.config/heimr/repo/heimr.toml", &list);
    world.works("Boss", &["commit", "--push"]);
    world.put("Desk/name", "Mini");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 1, "{said}");
    let before = world.config("Desk");
    assert_eq!(before, list);
    let (code, said) = world.heimr("Boss", &["fleet", "status"]);
    assert_eq!(code, 1, "{said}");
    let told = "macOS calls the agent's Mac Mini now, and heimr knows it as Desk; run `heimr machine rename Mini Desk --follow` there if it is Desk, or `heimr machine rename Desk Mini --follow` if it is Mini";
    assert!(words(&said).contains(told), "{said}");
    assert_eq!(world.branches(), "heimr/reports/Desk\nmain");
    let here = ["capture", "--to", "here", "--yes"];
    for args in [
        &["apply", "--yes"][..],
        &here,
        &["add", "wget", "--to", "here"],
    ] {
        let (code, said) = world.heimr("Desk", args);
        assert_eq!(code, 1, "{said}");
        assert!(words(&said).contains("this Mac Mini now"), "{said}");
    }
    assert_eq!(world.config("Desk"), before);
}

#[test]
fn a_computer_name_written_another_way_is_the_same_mac() {
    let list = trio().replace("Desk", "\"Büro\"");
    let world = World::new("new-written", &list, &["Boss", "Büro"]);
    world.works("Büro", &["apply", "--all", "--yes"]);
    world.works("Büro", &["agent", "install"]);
    for name in ["büro", "Bu\u{308}ro", "BÜRO"] {
        world.put("Büro/name", name);
        let (code, said) = world.agent_runs("Büro");
        assert_eq!(code, 0, "{said}");
        let said = world.works("Büro", &["status"]);
        assert!(said.contains("in sync on Büro"), "{said}");
    }
}

#[test]
fn a_mac_told_its_name_does_not_look_at_the_computer_name() {
    let world = World::new("new-told", &trio(), &["Boss", "Desk"]);
    world.works("Desk", &["--machine", "Desk", "apply", "--all", "--yes"]);
    world.works("Desk", &["agent", "install"]);
    world.names_the_agent("Desk", "Desk");
    world.put("Desk/name", "Mini");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    let mut told = world.command("Desk", env!("CARGO_BIN_EXE_heimr"));
    let out = told.env("HEIMR_MACHINE", "Desk").arg("status").output();
    let said = text(&out.unwrap());
    assert!(said.contains("in sync on Desk"), "{said}");
}

#[test]
fn a_new_computer_name_and_a_rename_from_afar_are_settled_by_one_command() {
    let world = two_controlled("new-afar");
    world.put("Desk/name", "Pult 2");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    assert_eq!(world.agent_runs("Desk").0, 1);
    world.works("Desk", &["sync"]);
    let follow = "heimr machine rename Desk Studio --follow";
    let (_, said) = world.heimr("Desk", &["apply", "--yes"]);
    assert!(words(&said).contains(follow), "{said}");
    let follow = ["machine", "rename", "Desk", "Studio", "--follow", "--yes"];
    world.works("Desk", &follow);
    world.works("Desk", &["status"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    studio_reports(&world);
}

#[test]
fn a_rename_from_afar_to_the_new_computer_name_asks_nothing() {
    let world = two_controlled("new-same-name");
    world.put("Desk/name", "Studio");
    assert_eq!(world.agent_runs("Desk").0, 1);
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    let said = world.works("Desk", &["sync"]);
    assert!(said.contains("in sync on Studio"), "{said}");
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
}

impl World {
    fn copied(&self, from: &str, to: &str, hardware: &str) {
        let done = Command::new("/bin/cp")
            .args(["-R", from, to])
            .current_dir(&self.dir)
            .status();
        assert!(done.unwrap().success());
        for agent in ["dev.heimr.agent", "dev.heimr.poll"] {
            let plist = format!("{to}/Library/LaunchAgents/{agent}.plist");
            let text = self.read(&plist);
            self.put(&plist, &text.replace(&self.at(from), &self.at(to)));
        }
        let _ = std::fs::remove_file(self.dir.join(to).join("launchctl"));
        self.put(&format!("{to}/name"), "Pult 2");
        self.put(&format!("{to}/hardware"), hardware);
    }

    fn only_desk_speaks(&self, copy: &str) {
        let key = self.at("control");
        let ask = ["fleet", "plan", "--key", &key, "--wait", "0"];
        self.works("Boss", &ask);
        let tip = ["rev-parse", "heimr/reports/Desk"];
        let before = self.git("origin.git", &tip);
        self.heimr(copy, &["agent", "poll"]);
        let started = self.read(&format!("{copy}/launchctl"));
        assert!(!started.contains("kickstart"), "{started}");
        let (code, said) = self.agent_runs(copy);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("changes nothing on this Mac"), "{said}");
        assert_eq!(self.git("origin.git", &tip), before);
        assert_eq!(self.agent_runs("Desk").0, 0);
        self.works("Boss", &["fleet", "status"]);
    }
}

#[test]
fn a_second_mac_with_the_files_of_another_does_not_speak_for_it() {
    let world = two_controlled("new-copied");
    world.copied("Desk", "Copy", "SECOND");
    world.only_desk_speaks("Copy");
    let agent = world.agent("Copy");
    let at: Vec<&str> = agent[1..5].iter().map(String::as_str).collect();
    let here = ["capture", "--to", "here", "--yes"];
    let said = world.works("Copy", &[&at[..], &here].concat());
    assert!(said.contains("added [machine.\"Pult 2\"]"), "{said}");
    world.works("Copy", &[&at[..], &["status"]].concat());
    let (code, said) = world.agent_runs("Copy");
    assert!(!words(&said).contains(CALLED), "{code} {said}");
}

#[test]
fn a_mac_whose_name_went_to_its_successor_does_not_speak_for_it() {
    let world = two_controlled("new-successor");
    world.copied("Desk", "Before", "FIRST");
    world.put("Desk/hardware", "SECOND");
    world.git("seed", &["pull", "--quiet"]);
    world.git(
        "seed",
        &["commit", "--quiet", "--allow-empty", "-m", "next"],
    );
    world.git("seed", &["push", "--quiet"]);
    world.works("Boss", &["sync"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 1, "{said}");
    assert!(said.contains(" agent install"), "{said}");
    world.works("Desk", &["agent", "install"]);
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.only_desk_speaks("Before");
}

#[test]
fn a_computer_name_no_section_can_have_leaves_one_command_that_works() {
    for (name, command) in [
        ("Pult, neu", "machine rename 'Pult, neu' Desk --follow"),
        ("mini", "machine rename mini Desk --follow"),
        ("-Desk", "machine rename --follow -- -Desk Desk"),
    ] {
        let world = two_controlled(&format!("new-unusable-{}", name.len()));
        world.put("Desk/name", name);
        let before = world.config("Desk");
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 1, "{said}");
        let said = words(&said);
        assert!(said.contains(command), "{said}");
        assert!(!said.contains("machine rename Desk"), "{said}");
        let (code, said) = world.heimr("Desk", &["status"]);
        assert_eq!(code, 1, "{said}");
        let said = words(&said);
        assert!(said.contains(command), "{said}");
        assert!(!said.contains("capture --to here"), "{said}");
        let mut args = vec!["machine", "rename", "--follow", "--yes", "--"];
        args.extend([name, "Desk"]);
        world.works("Desk", &args);
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        assert_eq!(world.config("Desk"), before);
        assert_eq!(
            world.git("Desk/.config/heimr/repo", &["status", "--short"]),
            ""
        );
    }
}

#[test]
fn a_mac_that_waits_for_its_section_keeps_its_deploy_key() {
    let world = two_controlled("waits-key");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    world.put("Desk/name", "Pult 2");
    assert_eq!(world.agent_runs("Desk").0, 1);
    let section = world.config("Desk") + "\n[machine.\"Pult 2\"]\n";
    world.put("seed/heimr.toml", &section);
    world.git("seed", &["commit", "--quiet", "-am", "next"]);
    world.git("seed", &["push", "--quiet"]);
    let before = world.config("Boss");
    let said = world.removes(&["Desk"], 1);
    assert!(world.is_let_in(), "{said}");
    let told = "Desk has a new computer name and has not settled its section yet its last report shows that macOS calls it Pult 2 now";
    assert!(said.contains(told), "{said}");
    assert!(said.contains(" heimr sync heimr fleet status "), "{said}");
    for wrong in ["heimr remote off", "heimr uninstall", "agent uninstall"] {
        assert!(!said.contains(wrong), "{said}");
    }
    assert_eq!(world.config("Boss"), before);
    world.git(BOSS, &["pull", "--quiet"]);
    let said = world.removes(&["Desk"], 1);
    assert!(!said.contains("heimr sync"), "{said}");
    assert!(world.is_let_in(), "{said}");
    let said = world.removes(&["Desk", "--delete-key"], 0);
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_mac_that_made_its_new_section_itself_keeps_its_key_while_the_control_mac_has_not_synced() {
    let world = two_controlled("not-synced");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    let said = world.removes(&["Desk"], 1);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("also came in as Pult 2"), "{said}");
    assert!(said.contains(" heimr sync heimr fleet trust "), "{said}");
}

#[test]
fn a_new_name_in_a_report_counts_only_until_the_mac_reports_under_it() {
    let world = two_controlled("settled-name");
    world.with_a_deploy_key();
    world.put("Desk/name", "Pult 2");
    assert_eq!(world.agent_runs("Desk").0, 1);
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    let said = world.removes(&["Desk"], 0);
    assert!(world.is_let_in(), "{said}");
    assert!(said.contains("also reports as Pult 2"), "{said}");
}

#[test]
fn both_names_of_a_mac_end_with_one_deletion_and_no_step_by_hand() {
    for trusted in [true, false] {
        let world = two_controlled(&format!("both-names-{trusted}"));
        world.with_a_deploy_key();
        world.goes_on_as("Pult 2");
        world.works("Boss", &["sync"]);
        if trusted {
            world.trusts_it_as("Pult 2");
        }
        let said = world.removes(&["Desk", "Pult 2"], 0);
        assert!(!world.is_let_in(), "{said}");
        assert_eq!(
            said.matches("is deleted from the Git host").count(),
            1,
            "{said}"
        );
        assert!(!said.contains("delete the deploy key"), "{said}");
    }
}

#[test]
fn a_mac_with_another_deploy_key_under_its_new_name_loses_the_old_one() {
    let world = two_controlled("replaced");
    world.with_a_deploy_key();
    world.goes_on_as("Pult 2");
    world.works("Boss", &["sync"]);
    world.trusts_it_as("Pult 2");
    let other = world.key_named("another");
    let mut notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    notes["deploy_keys"]["Pult 2"] = other.into();
    world.put(&world.fleet_file(), &notes.to_string());
    let said = world.removes(&["Desk"], 0);
    assert!(said.contains("is deleted from the Git host"), "{said}");
    assert!(!world.is_let_in(), "{said}");
}

#[test]
fn a_mac_that_ended_remote_control_before_its_section_was_settled_loses_its_key() {
    let world = two_controlled("off-unsettled");
    world.with_a_deploy_key();
    world.boss_has_no_files_of("Desk");
    world.put("Desk/name", "Pult 2");
    assert_eq!(world.agent_runs("Desk").0, 1);
    world.works("Desk", &["remote", "off"]);
    let said = world.removes(&["Desk"], 0);
    assert!(!world.is_let_in(), "{said}");
}

impl World {
    fn on_the_host(&self, name: &str) -> serde_json::Value {
        let shown = format!("heimr/reports/{name}:reports/{name}.json");
        serde_json::from_str(&self.git("origin.git", &["show", &shown])).unwrap()
    }

    fn next_commit(&self) {
        self.git("seed", &["pull", "--quiet"]);
        let commit = ["commit", "--quiet", "--allow-empty", "-m", "next"];
        self.git("seed", &commit);
        self.git("seed", &["push", "--quiet"]);
    }

    fn state_of(&self, mac: &str) -> serde_json::Value {
        let text = std::fs::read_to_string(self.state_file(mac)).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    fn state_file(&self, mac: &str) -> PathBuf {
        let folder = format!("{mac}/Library/Application Support/heimr");
        let mut found = std::fs::read_dir(self.dir.join(folder)).unwrap().flatten();
        let is_state = |name: &str| name.starts_with("state-") && name.ends_with(".json");
        let file = found.find(|f| is_state(&f.file_name().to_string_lossy()));
        file.unwrap().path()
    }

    fn started(&self, mac: &str) -> usize {
        let calls = self.dir.join(mac).join("launchctl");
        let calls = std::fs::read_to_string(calls).unwrap_or_default();
        calls.matches("kickstart").count()
    }

    fn asks_for(&self, command: &str) {
        let key = self.at("control");
        let ask = ["fleet", command, "--key", &key, "--wait", "0", "--yes"];
        self.works("Boss", &ask);
    }

    fn stays_silent(&self, copy: &str, section: &str) {
        self.next_commit();
        self.works("Boss", &["sync"]);
        self.asks_for("apply");
        let branch = format!("heimr/reports/{section}");
        let tip = || self.git("origin.git", &["rev-parse", &branch]);
        let before = tip();
        let started = self.started(copy);
        self.heimr(copy, &["agent", "poll"]);
        assert_eq!(self.started(copy), started);
        let (code, said) = self.agent_runs(copy);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("changes nothing on this Mac"), "{said}");
        assert_eq!(tip(), before, "{said}");
    }
}

#[test]
fn a_copied_mac_is_silent_after_its_agent_was_told_a_name() {
    let world = two_controlled("copy-followed");
    world.put("Desk/name", "Desk (2)");
    let keep = ["machine", "rename", "Desk (2)", "Desk", "--follow", "--yes"];
    world.works("Desk", &keep);
    assert_eq!(world.agent_runs("Desk").0, 0);
    assert!(world.agent("Desk").contains(&"--machine".to_string()));
    world.copied("Desk", "Copy", "SECOND");
    world.stays_silent("Copy", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
}

#[test]
fn a_copied_mac_is_silent_after_the_agent_was_installed_with_a_name() {
    let world = two_controlled("copy-named");
    world.names_the_agent("Desk", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.copied("Desk", "Copy", "SECOND");
    world.stays_silent("Copy", "Desk");
    let agent = world.agent("Copy");
    let at = |option: &str| {
        let at = agent.iter().position(|word| word == option).unwrap();
        [agent[at].as_str(), agent[at + 1].as_str()]
    };
    let at = [at("--repo"), at("--state")].concat();
    let (code, said) = world.heimr("Copy", &[&at[..], &["status"]].concat());
    assert_eq!(code, 1, "{said}");
    assert!(words(&said).contains(CALLED), "{said}");
}

#[test]
fn a_copied_mac_is_silent_after_a_rename_that_left_the_computer_name() {
    let world = two_controlled("copy-renamed");
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    world.works("Desk", &rename);
    world.works("Desk", &["--machine", "Studio", "commit", "--push"]);
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.works("Boss", &["sync"]);
    world.works("Boss", &rename);
    world.copied("Desk", "Copy", "SECOND");
    world.stays_silent("Copy", "Studio");
    world.put("Copy/name", "Desk");
    world.stays_silent("Copy", "Studio");
}

#[test]
fn a_mac_with_a_new_logic_board_goes_on_after_agent_install() {
    for (world, named) in [("board", false), ("board-named", true)] {
        let world = two_controlled(world);
        let mut install = vec!["agent", "install"];
        if named {
            install.splice(0..0, ["--machine", "Desk"]);
        }
        if named {
            world.names_the_agent("Desk", "Desk");
        }
        assert_eq!(world.agent_runs("Desk").0, 0);
        world.put("Desk/hardware", "SECOND");
        world.stays_silent("Desk", "Desk");
        let (_, said) = world.heimr("Desk", &["doctor", "--remote"]);
        assert!(said.contains(" agent install"), "{said}");
        let (code, said) = world.heimr("Desk", &["status"]);
        assert_eq!(code, 0, "{said}");
        assert!(
            said.contains("the agent changes nothing on this Mac"),
            "{said}"
        );
        assert!(said.contains("agent install"), "{said}");
        let said = world.works("Desk", &["--machine", "Desk", "status"]);
        assert!(
            !said.contains("the agent changes nothing on this Mac"),
            "{said}"
        );
        world.works("Desk", &install);
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        let said = world.works("Desk", &["status"]);
        assert!(
            !said.contains("the agent changes nothing on this Mac"),
            "{said}"
        );
    }
}

const NUMBER: &str = "only the number at the end is different, so heimr continues as Desk";

#[test]
fn a_mac_goes_on_when_macos_adds_a_number_to_its_name() {
    let world = two_controlled("number");
    for (n, name) in ["Desk (2)", "Desk (3)", "Desk (14)"]
        .into_iter()
        .enumerate()
    {
        world.put("Desk/name", name);
        world.git("seed", &["pull", "--quiet"]);
        let new = format!("newer {n}\n");
        world.put("seed/files/machines/Desk/.own", &new);
        world.git("seed", &["commit", "--quiet", "-am", "newer"]);
        world.git("seed", &["push", "--quiet"]);
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        let tip = world.git("seed", &["rev-parse", "HEAD"]);
        assert_eq!(world.git(REPO, &["rev-parse", "HEAD"]), tip);
        let report = world.on_the_host("Desk");
        assert!(report["called"].is_null(), "{report}");
        assert!(report["notes"].to_string().contains(NUMBER), "{report}");
        let said = words(&world.works("Desk", &["status"]));
        assert!(said.contains(NUMBER), "{said}");
        assert!(
            said.contains(&format!("macOS calls this Mac {name} now")),
            "{said}"
        );
        world.works("Desk", &["sync"]);
        world.works("Desk", &["apply", "--yes"]);
        assert_eq!(world.read("Desk/.own"), new);
    }
    world.put("Desk/name", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
    assert!(!world
        .works("Desk", &["status"])
        .contains("the number at the end"));
}

#[test]
fn a_mac_whose_section_has_a_number_goes_on_without_it() {
    let world = two_controlled("number-gone");
    world.works("Desk", &["machine", "rename", "Desk", "Desk (2)", "--yes"]);
    world.put("Desk/name", "Desk (2)");
    world.works("Desk", &["commit", "--push"]);
    assert_eq!(world.agent_runs("Desk").0, 0);
    for name in ["Desk", "Desk (3)", "Desk (2)"] {
        world.put("Desk/name", name);
        let said = world.works("Desk", &["status"]);
        assert_eq!(
            said.contains("the number at the end"),
            name == "Desk (3)",
            "{said}"
        );
        world.works("Desk", &["sync"]);
    }
}

#[test]
fn a_mac_without_remote_control_goes_on_with_a_number_too() {
    let world = World::new("number-alone", &trio(), &["Boss", "Desk"]);
    world.works("Desk", &["apply", "--all", "--yes"]);
    world.put("Desk/name", "Desk (2)");
    let said = words(&world.works("Desk", &["status"]));
    assert!(said.contains(NUMBER), "{said}");
    world.works("Desk", &["apply", "--yes"]);
}

#[test]
fn a_number_counts_only_on_the_noted_mac_and_without_a_section() {
    for (n, name) in [
        "Desk (1)",
        "Desk (0)",
        "Desk(2)",
        "Desk (x)",
        "Desk-2",
        "Desk (2) old",
    ]
    .into_iter()
    .enumerate()
    {
        let world = two_controlled(&format!("number-not-{n}"));
        world.put("Desk/name", name);
        let (code, said) = world.heimr("Desk", &["status"]);
        assert_eq!(code, 1, "{name}: {said}");
    }
    let world = two_controlled("number-other");
    world.put("Desk/name", "Desk (2)");
    world.put("Desk/hardware", "SECOND");
    assert_eq!(world.heimr("Desk", &["status"]).0, 1);
    let world = two_controlled("number-section");
    world.works("Boss", &["machine", "add", "Desk (2)"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    world.put("Desk/name", "Desk (2)");
    assert_eq!(world.heimr("Desk", &["status"]).0, 1);
}

#[test]
fn the_agent_notes_the_name_of_a_mac_that_only_reports() {
    let world = World::new("only-reports", &trio(), &["Boss", "Desk"]);
    let key = world.key_named("control");
    let key = format!("{key}\n");
    world.put("only.pub", &key);
    world.works("Desk", &["agent", "install"]);
    let allow = [
        "remote",
        "allow",
        "--mode",
        "read",
        "--key",
        &world.at("only.pub"),
    ];
    let (code, out) = world.in_a_terminal("Desk", &allow, "y\n");
    assert_eq!(code, 0, "{out}");
    assert_eq!(world.agent_runs("Desk").0, 0);
    let state = world.state_of("Desk");
    assert_eq!(
        (&state["machine"], &state["mac"]),
        (&"Desk".into(), &"FIRST".into())
    );
    assert!(state["named"].is_null(), "{state}");
    world.put("Desk/name", "Pult 2");
    world.agent_runs("Desk");
    assert_eq!(world.on_the_host("Desk")["called"], "Pult 2");
    let (code, said) = world.heimr("Desk", &["status"]);
    assert_eq!(code, 1, "{said}");
    assert!(words(&said).contains(CALLED), "{said}");
}

#[test]
fn a_noted_name_does_not_answer_the_question_of_a_rename() {
    let world = two_controlled("note-open");
    let edit = |state: &mut serde_json::Value| {
        let all = state.as_object_mut().unwrap();
        all.remove("machine");
        all.remove("named");
        all.remove("mac");
    };
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit"]);
    world.works("Boss", &["machine", "add", "Desk"]);
    world.works("Boss", &["commit", "--push"]);
    let mut state = world.state_of("Desk");
    edit(&mut state);
    std::fs::write(world.state_file("Desk"), state.to_string()).unwrap();
    for _ in 0..2 {
        world.agent_runs("Desk");
        assert!(world.state_of("Desk")["machine"].is_null());
    }
    let (code, said) = world.heimr("Desk", &["apply", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(world.state_of("Desk")["machine"].is_null(), "{said}");
}

#[test]
fn a_copied_mac_that_takes_a_section_names_no_rename_for_the_control_mac() {
    let world = two_controlled("copy-follows");
    world.copied("Desk", "Copy", "SECOND");
    world.put("Copy/name", "Mini");
    let agent = world.agent("Copy");
    let at: Vec<&str> = agent[1..5].iter().map(String::as_str).collect();
    let follow = ["machine", "rename", "Desk", "Mini", "--follow", "--yes"];
    let tip = ["rev-parse", "heimr/reports/Desk"];
    let before = world.git("origin.git", &tip);
    let said = world.works("Copy", &[&at[..], &follow].concat());
    assert!(!said.contains("heimr machine rename Desk Mini"), "{said}");
    assert!(!said.contains("On the Mac that controls"), "{said}");
    assert_eq!(world.git("origin.git", &tip), before, "{said}");
    let (code, said) = world.agent_runs("Copy");
    assert_eq!(code, 0, "{said}");
    assert!(world.branches().contains("heimr/reports/Mini"));
    assert_eq!(world.agent_runs("Desk").0, 0);
}

#[test]
fn a_mac_with_a_new_name_syncs_first_when_commits_may_wait() {
    let world = two_controlled("sync-first");
    world.works("Desk", &["sync"]);
    world.put("Desk/name", "Pult 2");
    let first = |said: &str| {
        let at = |what: &str| said.find(what);
        at("run heimr sync first").is_some() && at("heimr sync") < at("heimr machine rename")
    };
    for command in ["status", "apply"] {
        let (code, said) = world.heimr("Desk", &[command]);
        assert_eq!(code, 1, "{said}");
        assert!(!first(&words(&said)), "{said}");
    }
    std::fs::remove_file(world.dir.join(REPO).join(".git/FETCH_HEAD")).unwrap();
    let (code, said) = world.heimr("Desk", &["status"]);
    assert_eq!(code, 1, "{said}");
    assert!(first(&words(&said)), "{said}");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.git(REPO, &["fetch", "--quiet"]);
    for command in ["status", "apply"] {
        let (code, said) = world.heimr("Desk", &[command]);
        assert_eq!(code, 1, "{said}");
        assert!(first(&words(&said)), "{said}");
    }
    let (_, said) = world.heimr("Desk", &["sync"]);
    assert!(!first(&words(&said)), "{said}");
    assert!(world.config("Desk").contains("[machine.Studio]"), "{said}");
}

#[test]
fn a_new_logic_board_under_a_settled_name_can_be_settled_again() {
    for again in ["follow", "install"] {
        let world = two_controlled(&format!("board-settled-{again}"));
        world.put("Desk/name", "Pult 2");
        let keep = ["machine", "rename", "Pult 2", "Desk", "--follow", "--yes"];
        world.works("Desk", &keep);
        assert_eq!(world.agent_runs("Desk").0, 0);
        world.put("Desk/hardware", "SECOND");
        world.stays_silent("Desk", "Desk");
        match again {
            "follow" => world.works("Desk", &keep),
            _ => world.works("Desk", &["--machine", "Desk", "agent", "install"]),
        };
        let (code, said) = world.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
        world.works("Desk", &["status"]);
        assert_eq!(world.state_of("Desk")["mac"], "SECOND");
    }
}

#[test]
fn a_run_asks_for_the_computer_name_and_the_hardware_once() {
    let world = two_controlled("asks-once");
    for name in ["scutil", "ioreg"] {
        let file = format!("bin/{name}");
        let count = format!("#!/bin/bash\necho \"{name} $*\" >> \"$HEIMR_HOME/calls\"\n");
        let counted = world.read(&file).replacen("#!/bin/bash\n", &count, 1);
        world.put(&file, &counted);
    }
    for name in ["Desk", "Desk (2)", "Pult 2"] {
        world.put("Desk/name", name);
        world.put("Desk/calls", "");
        world.heimr("Desk", &["status"]);
        let calls = world.read("Desk/calls");
        assert_eq!(
            calls.matches("scutil --get ComputerName").count(),
            1,
            "{calls}"
        );
        assert!(calls.matches("ioreg").count() <= 1, "{calls}");
    }
}

impl World {
    fn at_paths(&self, mac: &str) -> Vec<String> {
        let agent = self.agent(mac);
        let at = |option: &str| {
            let at = agent.iter().position(|word| word == option).unwrap();
            [agent[at].clone(), agent[at + 1].clone()]
        };
        [at("--repo"), at("--state")].concat()
    }

    fn at_its_paths(&self, mac: &str, args: &[&str]) -> (i32, String) {
        let at = self.at_paths(mac);
        let at: Vec<&str> = at.iter().map(String::as_str).collect();
        let (code, said) = self.heimr(mac, &[&at[..], args].concat());
        (code, words(&said))
    }

    fn forgets_the_hardware(&self, mac: &str) {
        let mut state = self.state_of(mac);
        state.as_object_mut().unwrap().remove("mac");
        std::fs::write(self.state_file(mac), state.to_string()).unwrap();
    }
}

#[test]
fn a_copy_with_a_named_agent_gets_a_section_under_its_own_name() {
    let world = two_controlled("copy-section");
    world.names_the_agent("Desk", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.copied("Desk", "Copy", "SECOND");
    world.put("Copy/.own", "only the copy\n");
    let own = "Copy/.config/heimr/repo/files/machines/Desk/.own";
    let before = world.read(own);
    let (code, said) = world.agent_runs("Copy");
    let said = words(&said);
    assert_eq!(code, 1, "{said}");
    assert!(
        said.contains("--machine 'Pult 2' capture --to here"),
        "{said}"
    );
    assert!(said.contains("--machine 'Pult 2' agent install"), "{said}");
    let new = ["--machine", "Pult 2"];
    let here = [&new[..], &["capture", "--to", "here", "--yes"]].concat();
    let (code, said) = world.at_its_paths("Copy", &here);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains("added [machine.\"Pult 2\"]"), "{said}");
    assert_eq!(world.read(own), before);
    let install = [&new[..], &["agent", "install"]].concat();
    let (code, said) = world.at_its_paths("Copy", &install);
    assert_eq!(code, 0, "{said}");
    let (_, said) = world.agent_runs("Copy");
    assert!(!said.contains("changes nothing"), "{said}");
}

#[test]
fn doctor_finds_no_problem_in_a_number_from_macos() {
    let world = two_controlled("doctor-number");
    let (before, _) = world.heimr("Desk", &["doctor", "--remote"]);
    world.put("Desk/name", "Desk (2)");
    let (code, said) = world.heimr("Desk", &["doctor", "--remote"]);
    let said = words(&said);
    assert_eq!(code, before, "{said}");
    assert!(said.contains(NUMBER), "{said}");
    assert!(!said.contains("The agent runs as"), "{said}");
    let named = ["--machine", "Desk", "doctor", "--remote"];
    let (code, said) = world.heimr("Desk", &named);
    assert_eq!(code, before, "{said}");
    assert!(!said.contains("The agent runs as"), "{said}");
}

#[test]
fn a_mac_whose_agent_holds_says_so_in_agent_status_and_install() {
    for (n, name) in ["Desk", "Pult 2"].into_iter().enumerate() {
        let world = two_controlled(&format!("shows-hold-{n}"));
        world.copied("Desk", "Copy", "SECOND");
        world.put("Copy/name", name);
        let (code, said) = world.at_its_paths("Copy", &["agent", "status"]);
        assert_eq!(code, 1, "{said}");
        assert!(said.contains("changes nothing on this Mac"), "{said}");
        assert!(!said.contains("was completed"), "{said}");
        let settles = if n == 0 { " agent install" } else { TAKES };
        assert!(said.contains(settles.trim_start_matches("heimr")), "{said}");
        let (code, said) = world.at_its_paths("Copy", &["agent", "install"]);
        assert_eq!(code, i32::try_from(n).unwrap(), "{said}");
        assert_eq!(said.contains("answers them again"), n == 0, "{said}");
        assert_eq!(
            said.contains("changes nothing on this Mac"),
            n == 1,
            "{said}"
        );
        assert_eq!(world.agent_runs("Copy").0, i32::try_from(n).unwrap());
    }
}

#[test]
fn the_report_of_a_mac_with_a_new_name_names_sync_first_when_commits_wait() {
    let world = two_controlled("far-sync");
    world.works("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Boss", &["commit", "--push"]);
    world.put("Desk/name", "Pult 2");
    assert_eq!(world.agent_runs("Desk").0, 1);
    let report = world.on_the_host("Desk").to_string();
    assert!(
        report.contains("run `heimr sync` there first, and then `"),
        "{report}"
    );
}

#[test]
fn hardware_without_a_real_number_is_no_answer() {
    for (n, none) in ["", "00000000-0000-0000-0000-000000000000"]
        .into_iter()
        .enumerate()
    {
        let world = two_controlled(&format!("no-number-{n}"));
        world.put("Desk/hardware", none);
        assert_eq!(world.agent_runs("Desk").0, 0);
        assert_eq!(world.state_of("Desk")["mac"], "FIRST");
        world.forgets_the_hardware("Desk");
        assert_eq!(world.agent_runs("Desk").0, 0);
        assert!(world.state_of("Desk")["mac"].is_null());
    }
}

#[test]
fn a_run_that_fails_for_another_reason_notes_the_mac_all_the_same() {
    let world = two_controlled("red-notes");
    world.forgets_the_hardware("Desk");
    world.git("seed", &["pull", "--quiet"]);
    let config = world.read("seed/heimr.toml");
    world.put("seed/heimr.toml", &format!("{config}\nnonsense = [\n"));
    world.git("seed", &["commit", "--quiet", "-am", "broken"]);
    world.git("seed", &["push", "--quiet"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 1, "{said}");
    assert_eq!(world.state_of("Desk")["mac"], "FIRST");
}

#[test]
fn a_mac_is_noted_as_soon_as_a_command_gives_it_a_section() {
    for by_sync in [true, false] {
        let world = two_controlled(&format!("first-section-{by_sync}"));
        let origin = world.at("origin.git");
        world.put("New/name", "New");
        world.put("New/hardware", "THIRD");
        world.put("New/store.plist", EMPTY);
        world.git("", &["clone", "--quiet", &origin, "New/.config/heimr/repo"]);
        if by_sync {
            world.works("Boss", &["machine", "add", "New"]);
            world.works("Boss", &["commit", "--push"]);
            world.works("New", &["sync", "--no-status"]);
        } else {
            world.works("New", &["capture", "--to", "here", "--yes"]);
        }
        assert!(world.config("New").contains("[machine.New]"));
        let state = world.state_of("New");
        assert_eq!(
            (&state["machine"], &state["mac"]),
            (&"New".into(), &"THIRD".into())
        );
    }
}

impl World {
    fn names_the_agent(&self, mac: &str, name: &str) {
        for job in ["agent", "poll"] {
            let plist = format!("{mac}/Library/LaunchAgents/dev.heimr.{job}.plist");
            if !self.dir.join(&plist).exists() {
                continue;
            }
            let state = "<string>--state</string>";
            let named = format!("<string>--machine</string><string>{name}</string>{state}");
            let text = self.read(&plist);
            assert!(!text.contains("--machine"), "{text}");
            self.put(&plist, &text.replace(state, &named));
        }
    }

    fn jobs_name(&self, mac: &str) -> Vec<bool> {
        let named = |job| {
            let plist = format!("{mac}/Library/LaunchAgents/dev.heimr.{job}.plist");
            self.read(&plist).contains("<string>--machine</string>")
        };
        ["agent", "poll"].map(named).to_vec()
    }
}

#[test]
fn the_control_mac_sees_a_new_computer_name_after_an_install_from_afar() {
    for before in [false, true] {
        let world = two_controlled(&format!("afar-named-{before}"));
        if before {
            world.names_the_agent("Desk", "Desk");
            assert_eq!(world.jobs_name("Desk"), [true, true]);
        }
        world.works("Desk", &["--machine", "Desk", "agent", "install"]);
        assert_eq!(world.jobs_name("Desk"), [false, false]);
        assert_eq!(world.agent_runs("Desk").0, 0);
        world.put("Desk/name", "Pult 2");
        assert_eq!(world.agent_runs("Desk").0, 1);
        let (code, said) = world.heimr("Boss", &["fleet", "status"]);
        assert_eq!(code, 1, "{said}");
        assert!(words(&said).contains(CALLED), "{said}");
    }
}

#[test]
fn an_agent_keeps_a_name_that_is_not_the_computer_name() {
    let world = two_controlled("jobs-other-name");
    let rename = ["machine", "rename", "Desk", "Studio", "--yes"];
    world.works("Desk", &rename);
    assert_eq!(world.jobs_name("Desk"), [true, true]);
    world.works("Desk", &["--machine", "Studio", "agent", "install"]);
    assert_eq!(world.jobs_name("Desk"), [true, true]);
    world.put("Desk/name", "Studio");
    world.works("Desk", &["--machine", "Studio", "agent", "install"]);
    assert_eq!(world.jobs_name("Desk"), [false, false]);
}

#[test]
fn a_rename_to_the_computer_name_takes_the_name_out_of_the_agent() {
    let world = two_controlled("jobs-renamed");
    world.names_the_agent("Desk", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.put("Desk/name", "Pult 2");
    world.works("Desk", &["machine", "rename", "Desk", "Pult 2", "--yes"]);
    assert_eq!(world.jobs_name("Desk"), [false, false]);
    world.works("Desk", &["commit", "--push"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
}

#[test]
fn an_agent_keeps_its_name_when_the_computer_name_stands_for_another() {
    let world = two_controlled("jobs-settled");
    world.put("Desk/name", "Pult 2");
    let keep = ["machine", "rename", "Pult 2", "Desk", "--follow", "--yes"];
    world.works("Desk", &keep);
    world.works("Boss", &["machine", "add", "Pult 2"]);
    world.works("Boss", &["commit", "--push"]);
    world.works("Desk", &["sync"]);
    let install = ["--machine", "Pult 2", "agent", "install"];
    let (code, said) = world.heimr("Desk", &install);
    assert_eq!(code, 1, "{said}");
    let settles = "heimr --machine Desk agent install";
    in_order(
        &words(&said),
        &["the agent on this Mac still uses the name Pult 2", settles],
    );
    assert_eq!(world.jobs_name("Desk"), [true, true]);
}

#[test]
fn doctor_says_what_keeps_apply_from_running() {
    let world = two_controlled("doctor-holds");
    let ready = "ready for heimr apply";
    let (_, said) = world.heimr("Desk", &["doctor"]);
    assert!(!words(&said).contains("changes nothing"), "{said}");
    world.put("Desk/name", "Pult 2");
    let (code, said) = world.heimr("Desk", &["doctor"]);
    let said = words(&said);
    assert_eq!(code, 1, "{said}");
    assert!(!said.contains(ready), "{said}");
    assert!(said.contains(CALLED) && said.contains(TAKES), "{said}");
    let world = two_controlled("doctor-another");
    let boss = ["--machine", "Boss", "doctor"];
    let (code, said) = world.heimr("Desk", &boss);
    assert_eq!(code, 1, "{said}");
    assert!(words(&said).contains("belongs to Desk"), "{said}");
}

#[test]
fn capture_makes_no_section_the_other_commands_refuse() {
    let world = two_controlled("capture-comma");
    let before = world.config("Desk");
    for name in ["Night, Sky", "@night"] {
        let here = ["--machine", name, "capture", "--to", "here", "--yes"];
        let (code, said) = world.heimr("Desk", &here);
        assert_eq!(code, 2, "{said}");
        assert_eq!(world.config("Desk"), before, "{said}");
    }
    let here = ["--machine", "Night Sky", "capture", "--to", "here", "--yes"];
    world.works("Desk", &here);
    assert!(world.config("Desk").contains("[machine.\"Night Sky\"]"));
}

const OTHER_HARDWARE: &str = "heimr last ran on other hardware here, so this Mac is either a copy of Desk or Desk with new hardware";
const OWN_SECTION: &str = "--machine 'Pult 2' capture --to here";
const LOSES: &str = "if Desk is still in use on another Mac, that Mac loses its section";

impl World {
    fn publishes(&self, mac: &str) {
        let (code, said) = self.at_its_paths(mac, &["commit", "--push"]);
        assert_eq!(code, 0, "{said}");
    }

    fn desk_goes_on(&self, section: &str) {
        self.works("Desk", &["sync"]);
        assert!(self.config("Desk").contains(section));
        self.works("Desk", &["apply", "--all", "--yes"]);
        let (code, said) = self.agent_runs("Desk");
        assert_eq!(code, 0, "{said}");
    }
}

fn in_order(said: &str, parts: &[&str]) {
    let mut rest = said;
    for part in parts {
        let at = rest.find(part);
        let at = at.unwrap_or_else(|| panic!("{part:?} is missing or too early in {said}"));
        rest = &rest[at + part.len()..];
    }
}

#[test]
fn the_first_command_on_a_copied_mac_leaves_the_section_of_the_original() {
    for named in [false, true] {
        let world = two_controlled(&format!("copy-first-{named}"));
        if named {
            world.names_the_agent("Desk", "Desk");
        }
        assert_eq!(world.agent_runs("Desk").0, 0);
        world.copied("Desk", "Copy", "SECOND");
        let agent = "--machine 'Pult 2' agent install";
        let [takes, keeps] = [TAKES, KEEPS].map(|way| way.trim_start_matches("heimr "));
        let ways = match named {
            true => vec![OWN_SECTION, agent, takes, keeps],
            false => vec![OWN_SECTION, takes, keeps],
        };
        let order = match named {
            true => "run the first and then the second one if this Mac is a copy; it gets a section of its own, and the original keeps its section run the third one if this Mac replaces Desk and is Pult 2 from now on, or the fourth one if this Mac replaces Desk and keeps that name",
            false => "run the first one if this Mac is a copy; it gets a section of its own, and the original keeps its section run the second one if this Mac replaces Desk and is Pult 2 from now on, or the third one if this Mac replaces Desk and keeps that name",
        };
        let told = [&[OTHER_HARDWARE, CALLED, order][..], &ways].concat();
        for args in [&["apply", "--yes"][..], &["status"], &["agent", "run"]] {
            let (code, said) = world.at_its_paths("Copy", args);
            assert_eq!(code, 1, "{said}");
            in_order(&said, &told);
        }
        for args in [&["doctor"][..], &["doctor", "--remote"]] {
            let (code, said) = world.at_its_paths("Copy", args);
            assert_eq!(code, 1, "{said}");
            in_order(&said, &[&[OTHER_HARDWARE][..], &ways].concat());
        }
        let before = world.config("Desk");
        let first = ["--machine", "Pult 2", "capture", "--to", "here", "--yes"];
        let (code, said) = world.at_its_paths("Copy", &first);
        assert_eq!(code, 0, "{said}");
        world.publishes("Copy");
        world.desk_goes_on("[machine.Desk]");
        let after = world.config("Desk");
        assert!(after.contains("[machine.\"Pult 2\"]"), "{after}");
        let kept = before.lines().all(|line| after.contains(line));
        assert!(kept, "{before} {after}");
        assert!(world
            .dir
            .join(REPO)
            .join("files/machines/Desk/.own")
            .exists());
    }
}

#[test]
fn a_copied_mac_with_a_section_is_shown_that_one_first() {
    let world = two_controlled("copy-has-section");
    world.copied("Desk", "Copy", "SECOND");
    world.put("Copy/name", "Mini");
    let (code, said) = world.at_its_paths("Copy", &["status"]);
    assert_eq!(code, 1, "{said}");
    let told = [
        OTHER_HARDWARE,
        "run the first one if this Mac is a copy; it uses [machine.Mini] then, and the original keeps its section",
        "run the second one if this Mac replaces Desk and keeps that name",
        "machine rename Desk Mini --follow",
        "machine rename Mini Desk --follow",
    ];
    in_order(&said, &told);
    assert_eq!(said.matches("rename Desk Mini").count(), 1, "{said}");
}

#[test]
fn a_copied_mac_with_an_unusable_name_needs_another_one_first() {
    let world = two_controlled("copy-unusable");
    world.copied("Desk", "Copy", "SECOND");
    world.put("Copy/name", "Pult, neu");
    let (code, said) = world.at_its_paths("Copy", &["status"]);
    assert_eq!(code, 1, "{said}");
    let told = [
        OTHER_HARDWARE,
        "if this Mac is a copy, change its name in System Settings first, because",
        "run the command if this Mac replaces Desk and keeps that name",
        "machine rename 'Pult, neu' Desk --follow",
    ];
    in_order(&said, &told);
    assert!(!said.contains("capture --to here"), "{said}");
}

#[test]
fn a_mac_that_replaces_another_takes_its_section_and_hears_what_that_costs() {
    let world = two_controlled("replaces");
    world.put("Desk/hardware", "SECOND");
    world.put("Desk/name", "Pult 2");
    let (_, said) = world.heimr("Desk", &["status"]);
    in_order(&words(&said), &[OWN_SECTION, TAKES, KEEPS]);
    let rename = ["machine", "rename", "Desk", "Pult 2"];
    let (code, said) = world.heimr("Desk", &rename);
    assert_eq!(code, 2, "{said}");
    assert!(words(&said).contains(LOSES), "{said}");
    let said = world.works("Desk", &[&rename[..], &["--yes"]].concat());
    assert!(words(&said).contains(LOSES), "{said}");
    world.works("Desk", &["commit", "--push"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
    assert!(world.config("Desk").contains("[machine.\"Pult 2\"]"));
}

#[test]
fn a_rename_on_the_same_hardware_or_from_afar_speaks_of_no_loss() {
    let world = two_controlled("no-loss");
    world.put("Desk/name", "Pult 2");
    let rename = ["machine", "rename", "Desk", "Pult 2", "--yes"];
    let said = world.works("Desk", &rename);
    assert!(!words(&said).contains("loses its section"), "{said}");
    let said = world.works("Boss", &rename);
    assert!(!words(&said).contains("loses its section"), "{said}");
}

#[test]
fn a_mac_whose_name_was_taken_by_a_copy_gets_a_section_again() {
    let world = two_controlled("copy-took");
    world.copied("Desk", "Copy", "SECOND");
    let rename = ["machine", "rename", "Desk", "Pult 2", "--yes"];
    let (code, said) = world.at_its_paths("Copy", &rename);
    assert_eq!(code, 0, "{said}");
    assert!(said.contains(LOSES), "{said}");
    world.publishes("Copy");
    let (_, said) = world.heimr("Desk", &["sync"]);
    let shows = "if another Mac took the name Pult 2, heimr apply shows the way on";
    assert_eq!(words(&said).matches(shows).count(), 1, "{said}");
    let (code, said) = world.heimr("Desk", &["apply", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(!words(&said).contains("shows the way on"), "{said}");
    let way = "if another Mac took the name Pult 2, heimr machine add Desk gives this one a section of its own again, and heimr machine rename Desk 'Pult 2' --keep settles it then";
    assert!(words(&said).contains(way), "{said}");
    world.works("Desk", &["machine", "add", "Desk"]);
    let keep = ["machine", "rename", "Desk", "Pult 2", "--keep"];
    world.works("Desk", &keep);
    world.works("Desk", &["commit", "--push"]);
    world.desk_goes_on("[machine.Desk]");
}

#[test]
fn a_copied_mac_whose_original_was_renamed_gets_a_section_of_its_own() {
    let world = two_controlled("copy-renamed-since");
    world.copied("Desk", "Copy", "SECOND");
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.put("Desk/name", "Studio");
    world.works("Desk", &["commit", "--push"]);
    let repo = "Copy/.config/heimr/repo";
    world.git(repo, &["pull", "--quiet", "--rebase"]);
    world.put(&format!("{repo}/files/home/.shared"), "for every Mac\n");
    let (_, said) = world.at_its_paths("Copy", &["status"]);
    let hint = "if this Mac is a copy; heimr apply changes nothing before that";
    in_order(&said, &[OWN_SECTION, OWN_SECTION, hint]);
    let (code, said) = world.at_its_paths("Copy", &["apply", "--yes"]);
    assert_eq!(code, 1, "{said}");
    let told = [
        OTHER_HARDWARE,
        "run the first one if this Mac is a copy",
        "run the second one if this Mac replaces Desk and is Studio from now on",
        OWN_SECTION,
        "machine rename Desk Studio --follow",
    ];
    in_order(&said, &told);
    let first = ["--machine", "Pult 2", "capture", "--to", "here", "--yes"];
    let (code, said) = world.at_its_paths("Copy", &first);
    assert_eq!(code, 0, "{said}");
    let (_, said) = world.at_its_paths("Copy", &["status"]);
    assert!(!said.contains("changes nothing"), "{said}");
    world.publishes("Copy");
    world.desk_goes_on("[machine.Studio]");
}

#[test]
fn a_copy_under_the_same_name_is_told_to_change_it_first() {
    let world = two_controlled("copy-same-name");
    world.copied("Desk", "Copy", "SECOND");
    world.put("Copy/name", "Desk");
    let (code, said) = world.at_its_paths("Copy", &["agent", "run"]);
    assert_eq!(code, 1, "{said}");
    let told = [
        OTHER_HARDWARE,
        "if it is a copy, give it a name of its own in System Settings first",
        "run the command if this Mac replaces Desk or has a new logic board",
        " agent install",
    ];
    in_order(&said, &told);
}

const BOTH_GO_ON: &str = "if the Mac it ran on is still in use, both continue as";

impl World {
    fn renames_the_original(&self, copy: &str) {
        self.copied("Desk", "Copy", "SECOND");
        self.put("Copy/name", copy);
        self.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
        self.put("Desk/name", "Studio");
        self.works("Desk", &["commit", "--push"]);
        self.git("Copy/.config/heimr/repo", &["pull", "--quiet", "--rebase"]);
    }
}

#[test]
fn a_copy_that_cannot_keep_its_name_is_told_so_after_a_rename_of_the_original() {
    for (n, (name, why)) in [
        ("Desk", "because the original was called Desk too"),
        ("Mini", "because there is a [machine.Mini] already"),
        (
            "Pult, neu",
            "because \"Pult, neu\" does not work as the name",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let world = two_controlled(&format!("copy-no-name-{n}"));
        world.renames_the_original(name);
        for args in [&["apply", "--yes"][..], &["agent", "run"]] {
            let (code, said) = world.at_its_paths("Copy", args);
            assert_eq!(code, 1, "{said}");
            let shown = said.rsplit("changes nothing on this Mac").next().unwrap();
            let told = [
                OTHER_HARDWARE,
                "if this Mac is a copy, change its name in System Settings first,",
                why,
                "run the command if this Mac replaces Desk and is Studio from now on",
                "machine rename Desk Studio --follow",
            ];
            in_order(shown, &told);
            assert_eq!(shown.matches(" machine rename ").count(), 1, "{said}");
            assert!(!shown.contains("capture --to here"), "{said}");
        }
        let follow = ["machine", "rename", "Desk", "Studio", "--follow"];
        let (code, said) = world.at_its_paths("Copy", &follow);
        assert_eq!(code, 2, "{said}");
        assert!(said.contains(&format!("{BOTH_GO_ON} Studio")), "{said}");
        world.put("Copy/name", "Pult 2");
        let (_, said) = world.at_its_paths("Copy", &["apply", "--yes"]);
        in_order(
            &said,
            &["run the first one if this Mac is a copy", OWN_SECTION],
        );
        let first = ["--machine", "Pult 2", "capture", "--to", "here", "--yes"];
        let (code, said) = world.at_its_paths("Copy", &first);
        assert_eq!(code, 0, "{said}");
        world.publishes("Copy");
        world.desk_goes_on("[machine.Studio]");
    }
}

#[test]
fn apply_and_the_agent_of_a_copy_name_the_same_commands() {
    let world = two_controlled("copy-same-order");
    world.renames_the_original("Pult 2");
    let shown = |args: &[&str]| {
        let (code, said) = world.at_its_paths("Copy", args);
        assert_eq!(code, 1, "{said}");
        let at = said.find("changes nothing on this Mac").unwrap();
        said[at..].to_string()
    };
    let applies = shown(&["apply", "--yes"]);
    assert!(applies.contains("machine rename Desk Studio --follow"));
    assert_eq!(shown(&["agent", "run"]), applies);
    assert_eq!(shown(&["agent", "status"]).find(&applies), Some(0));
}

const STILL_GOES_BY: &str =
    "the agent on this Mac still uses the name Desk, and what heimr remembers here belongs to";

#[test]
fn a_copy_with_its_own_section_does_not_speak_under_the_old_name_of_its_agent() {
    let world = two_controlled("copy-half-done");
    world.names_the_agent("Desk", "Desk");
    assert_eq!(world.agent_runs("Desk").0, 0);
    world.copied("Desk", "Copy", "SECOND");
    let first = ["--machine", "Pult 2", "capture", "--to", "here", "--yes"];
    let (code, said) = world.at_its_paths("Copy", &first);
    assert_eq!(code, 0, "{said}");
    let install = "--machine 'Pult 2' agent install";
    in_order(&said, &["added [machine.\"Pult 2\"]", install]);
    world.publishes("Copy");
    let tip = || world.git("origin.git", &["rev-parse", "heimr/reports/Desk"]);
    let before = tip();
    world.next_commit();
    world.works("Boss", &["sync"]);
    world.asks_for("apply");
    let started = world.started("Copy");
    world.at_its_paths("Copy", &["--machine", "Desk", "agent", "poll"]);
    assert_eq!(world.started("Copy"), started);
    let (code, said) = world.agent_runs("Copy");
    assert_eq!(code, 1, "{said}");
    in_order(&words(&said), &[STILL_GOES_BY, "Pult 2", install]);
    assert_eq!(tip(), before, "{said}");
    for args in [&["status"][..], &["doctor"], &["doctor", "--remote"]] {
        let (_, said) = world.at_its_paths("Copy", args);
        in_order(&said, &[STILL_GOES_BY, "Pult 2", install]);
    }
    let settle = ["--machine", "Pult 2", "agent", "install"];
    let (code, said) = world.at_its_paths("Copy", &settle);
    assert_eq!(code, 0, "{said}");
    let (_, said) = world.agent_runs("Copy");
    assert!(!said.contains("uses"), "{said}");
    assert!(world.branches().contains("heimr/reports/Pult"), "{said}");
    assert_eq!(tip(), before, "{said}");
    let (_, said) = world.at_its_paths("Copy", &["status"]);
    assert!(!said.contains("still uses"), "{said}");
    assert_eq!(world.agent_runs("Desk").0, 0);
}

#[test]
fn a_renamed_mac_hears_that_its_agent_kept_the_old_name() {
    let world = two_controlled("agent-leftover");
    world.put("Desk/name", "Studio");
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.works("Desk", &["commit", "--push"]);
    let said = world.works("Desk", &["status"]);
    assert!(!words(&said).contains(STILL_GOES_BY), "{said}");
    world.names_the_agent("Desk", "Desk");
    for args in [&["status"][..], &["doctor"], &["doctor", "--remote"]] {
        let (_, said) = world.heimr("Desk", args);
        let install = "heimr --machine Studio agent install";
        in_order(&words(&said), &[STILL_GOES_BY, "Studio", install]);
    }
    world.works("Desk", &["--machine", "Studio", "agent", "install"]);
    let (code, said) = world.agent_runs("Desk");
    assert_eq!(code, 0, "{said}");
}

#[test]
fn an_agent_under_the_new_name_of_the_original_names_the_rename_that_settles_it() {
    let world = two_controlled("copy-called-as-original");
    world.renames_the_original("Studio");
    let (code, said) = world.at_its_paths("Copy", &["agent", "install"]);
    assert_eq!(code, 1, "{said}");
    let shown = said.rsplit("changes nothing on this Mac").next().unwrap();
    let follow = "machine rename Desk Studio --follow";
    in_order(shown, &["until this Mac is confirmed as Studio", follow]);
    assert!(!shown.contains(" agent install"), "{said}");
    let follow = ["machine", "rename", "Desk", "Studio", "--follow", "--yes"];
    let (code, said) = world.at_its_paths("Copy", &follow);
    assert_eq!(code, 0, "{said}");
    let (_, said) = world.agent_runs("Copy");
    assert!(!said.contains("changes nothing"), "{said}");
}

#[test]
fn keeping_the_name_on_other_hardware_says_that_both_macs_go_on() {
    let world = two_controlled("both-go-on");
    world.put("Desk/name", "Pult 2");
    let keep = ["machine", "rename", "Pult 2", "Desk", "--follow"];
    let both = format!("{BOTH_GO_ON} Desk");
    let (code, said) = world.heimr("Desk", &keep);
    assert_eq!(code, 2, "{said}");
    assert!(!words(&said).contains(&both), "{said}");
    world.copied("Desk", "Copy", "SECOND");
    let (code, said) = world.at_its_paths("Copy", &keep);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains(&both), "{said}");
    world.put("Copy/name", "Mini");
    let own = ["machine", "rename", "Desk", "Mini", "--follow"];
    let (code, said) = world.at_its_paths("Copy", &own);
    assert_eq!(code, 2, "{said}");
    assert!(!said.contains(BOTH_GO_ON), "{said}");
}

#[test]
fn a_rename_that_never_arrived_leads_back_to_the_old_name() {
    let world = two_controlled("leads-back");
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    world.put("Desk/name", "Studio");
    let lost = "git restore heimr.toml; git commit -qm note -- .heimr; git push -q";
    by_shell(&world, "Desk", lost);
    world.copied("Desk", "Copy", "SECOND");
    let back = "machine rename Studio Desk --follow";
    let (_, said) = world.heimr("Desk", &["sync"]);
    let said = words(&said);
    assert!(
        said.contains(&format!("{back}` takes the name Desk")),
        "{said}"
    );
    assert!(!said.contains("takes the new"), "{said}");
    for (name, why) in [
        ("Studio", "because the original was called Studio too"),
        ("Desk", "because there is a [machine.Desk] already"),
    ] {
        world.put("Copy/name", name);
        let (code, said) = world.at_its_paths("Copy", &["apply", "--yes"]);
        assert_eq!(code, 1, "{said}");
        let shown = said.rsplit("changes nothing on this Mac").next().unwrap();
        in_order(
            shown,
            &["so this Mac is either a copy of Studio", why, back],
        );
        assert!(!shown.contains("capture --to here"), "{said}");
    }
    world.put("Copy/name", "Pult 2");
    let (code, said) = world.at_its_paths("Copy", &["apply", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("nothing is changed"), "{said}");
    let own = ["--machine", "Pult 2", "capture", "--to", "here", "--yes"];
    let (code, said) = world.at_its_paths("Copy", &own);
    assert_eq!(code, 0, "{said}");
    world.publishes("Copy");
    world.works(
        "Desk",
        &["machine", "rename", "Studio", "Desk", "--follow", "--yes"],
    );
    world.put("Desk/name", "Desk");
    world.desk_goes_on("[machine.Desk]");
}

#[test]
fn a_copy_comes_first_when_a_new_mac_has_the_old_name_of_the_original() {
    let world = two_controlled("copy-before-two");
    world.renames_the_original("Pult 2");
    world.works("Boss", &["sync"]);
    a_new_desk(&world, "Boss");
    world.git("Copy/.config/heimr/repo", &["pull", "--quiet", "--rebase"]);
    let (code, said) = world.at_its_paths("Copy", &["apply", "--yes"]);
    assert_eq!(code, 1, "{said}");
    let shown = said.rsplit("changes nothing on this Mac").next().unwrap();
    let follow = "machine rename Desk Studio --follow";
    let keep = "machine rename Desk Studio --keep";
    in_order(shown, &[OWN_SECTION, follow, keep]);
}

const DIRECT_LINE: &str = r#"#!/bin/bash
export HOME="@/Desk" HEIMR_HOME="@/Desk"
cd "$HOME"
line=$(tail -1 .ssh/authorized_keys)
command="${line#*command=\"}"
exec /bin/zsh -f -c "${command%%\" ssh-*}"
"#;

const STARTS_THE_AGENT: &str = r#"#!/bin/bash
echo "$*" >> "$HEIMR_HOME/launchctl"
case "$*" in
  bootstrap*dev.heimr.agent.plist | kickstart*dev.heimr.agent) nohup /bin/bash "$HEIMR_HOME/agent.sh" > "$HEIMR_HOME/agent.out" 2>&1 & ;;
esac
exit 0
"#;

impl World {
    fn tool(&self, name: &str, script: &str) {
        let path = self.dir.join("bin").join(name);
        std::fs::write(&path, script.replace('@', &self.at(""))).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn lets_launchd_start_the_agent(&self, mac: &str) {
        let words = self.agent(mac);
        let quoted: Vec<String> = words.iter().map(|word| format!("'{word}'")).collect();
        self.put(
            &format!("{mac}/agent.sh"),
            &format!("exec {}\n", quoted.join(" ")),
        );
        self.tool("launchctl", STARTS_THE_AGENT);
    }

    fn reloads(&self, mac: &str) -> usize {
        let calls = self.read(&format!("{mac}/launchctl"));
        let loads =
            |line: &&str| line.starts_with("bootstrap ") && line.ends_with("dev.heimr.agent.plist");
        calls.lines().filter(loads).count()
    }

    fn reports_soon_as(&self, name: &str) -> bool {
        let branch = format!("heimr/reports/{name}");
        (0..100).any(|_| {
            std::thread::sleep(Duration::from_millis(200));
            self.branches().contains(&branch)
        })
    }
}

#[test]
fn a_direct_request_to_a_mac_with_a_new_computer_name_gets_the_same_answer() {
    let world = two_controlled("direct-anew");
    world.tool("ssh", DIRECT_LINE);
    world.lets_launchd_start_the_agent("Desk");
    let key = world.at("control");
    let plan = |machine: &str| {
        let ask = [
            "fleet",
            "plan",
            "--machines",
            machine,
            "--direct",
            "--key",
            &key,
            "--wait",
            "60",
        ];
        world.heimr("Boss", &ask)
    };
    let (code, said) = plan("Desk");
    assert_eq!(code, 0, "{said}");
    world.put("Desk/name", "Pult 2");
    let (code, said) = plan("Desk");
    assert_eq!(code, 1, "{said}");
    let told = "macOS calls the agent's Mac Pult 2 now, and heimr knows it as Desk; run `heimr machine rename Desk 'Pult 2'` there if it is Pult 2, or `heimr machine rename 'Pult 2' Desk --follow` if it is Desk";
    assert!(words(&said).contains(told), "{said}");
    assert!(!said.contains("is its new name"), "{said}");
}

#[test]
fn the_agent_runs_at_once_after_a_rename_to_the_new_computer_name() {
    let world = two_controlled("starts-at-once");
    world.lets_launchd_start_the_agent("Desk");
    world.put("Desk/name", "Studio");
    let before = world.reloads("Desk");
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert_eq!(world.reloads("Desk"), before + 1);
    assert!(
        world.reports_soon_as("Studio"),
        "{}",
        world.read("Desk/agent.out")
    );
    assert_eq!(world.jobs_name("Desk"), [false, false]);
    world.works("Desk", &["commit", "--push"]);
    world.works("Desk", &["machine", "rename", "Mini", "Old", "--yes"]);
    assert_eq!(world.reloads("Desk"), before + 1);
}

#[test]
fn a_mac_whose_section_was_removed_after_a_rename_can_get_one_again() {
    for back in [false, true] {
        let world = three(&format!("removed-after-a-rename-{back}"));
        world.works("Desk", &["machine", "rename", "Desk", "Old", "--yes"]);
        world.works("Desk", &["commit", "--push"]);
        world.works("Boss", &["sync"]);
        a_new_desk(&world, "Boss");
        world.without_files_of("Boss", "Old");
        world.works("Boss", &["machine", "remove", "Old", "--yes"]);
        world.works("Boss", &["commit", "--push"]);
        world.heimr("Desk", &["sync", "--no-status"]);
        let said = stopped(&world, "Desk", &APPLY);
        let ways = [
            "run the first one if [machine.Desk] is still the section of this Mac",
            "run the second and then the third one if [machine.Desk] is for another Mac now",
            "heimr machine rename Old Desk --follow",
            "heimr machine add Old",
            "heimr machine rename Old Desk --keep",
        ];
        in_order(&words(&said), &ways);
        assert_eq!(value(&world, "Desk"), "1");
        if back {
            world.works(
                "Desk",
                &["machine", "rename", "Old", "Desk", "--follow", "--yes"],
            );
            world.works("Desk", &APPLY);
            assert_eq!(value(&world, "Desk"), "3");
            continue;
        }
        world.works("Desk", &["machine", "add", "Old"]);
        world.works("Desk", &["machine", "rename", "Old", "Desk", "--keep"]);
        world.works("Desk", &["commit", "--push"]);
        asks_nothing(&world, "Desk", "a section again");
        assert_ne!(value(&world, "Desk"), "3");
        assert!(world.config("Desk").contains("[machine.Old]"));
    }
}

#[test]
fn a_rename_that_git_took_back_on_the_controlling_mac_can_be_taken_back_there_too() {
    let world = two_controlled("taken-back-by-git");
    let forward = ["machine", "rename", "Desk", "Studio", "--yes"];
    let back = ["machine", "rename", "Studio", "Desk"];
    let before: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    world.works("Boss", &forward);
    by_shell(&world, "Boss", "git reset -q --hard");
    world.heimr("Boss", &["fleet", "status"]);
    let (code, said) = world.heimr("Boss", &forward);
    assert_eq!(code, 1, "{said}");
    let ways = [
        "trusts the report key of a Mac called Studio",
        "if it is the same Mac and the rename was reverted",
        "if Studio was another Mac",
        "heimr machine rename Studio Desk",
        "heimr fleet remove Studio",
    ];
    in_order(&words(&said), &ways);
    world.works("Boss", &[&back[..], &["--yes"]].concat());
    let after: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    assert_eq!(after["trusted"], before["trusted"]);
    let said = world.works("Boss", &["fleet", "status"]);
    assert!(!said.contains("not trusted"), "{said}");
    world.works("Boss", &forward);
}

#[test]
fn a_rename_onto_the_name_of_another_controlled_mac_names_only_its_removal() {
    let world = two_controlled("name-of-another");
    let mut notes: serde_json::Value = serde_json::from_str(&world.fleet_notes()).unwrap();
    notes["trusted"]["Studio"] = "SHA256:of-another-one".into();
    world.put(&world.fleet_file(), &notes.to_string());
    let (code, said) = world.heimr("Boss", &["machine", "rename", "Desk", "Studio", "--yes"]);
    assert_eq!(code, 1, "{said}");
    assert!(said.contains("heimr fleet remove Studio"), "{said}");
    assert!(!said.contains("rename Studio Desk"), "{said}");
}

#[test]
fn apply_and_the_agent_name_the_same_way_back_after_a_rename_that_git_took_back() {
    let world = two_controlled("same-way-back");
    world.put("Desk/name", "Studio");
    world.works("Desk", &["machine", "rename", "Desk", "Studio", "--yes"]);
    by_shell(&world, "Desk", "git reset -q --hard");
    let shown = |args: &[&str]| {
        let (code, said) = world.at_its_paths("Desk", args);
        assert_eq!(code, 1, "{said}");
        let at = said
            .find("changes nothing on this Mac")
            .unwrap_or_else(|| panic!("{said}"));
        said[at..].to_string()
    };
    let applies = shown(&["apply", "--yes"]);
    assert!(
        applies.contains("machine rename Studio Desk --follow"),
        "{applies}"
    );
    assert_eq!(shown(&["agent", "run"]), applies);
    assert_eq!(shown(&["agent", "status"]).find(&applies), Some(0));
}

#[test]
fn a_swap_published_by_another_mac_never_offers_to_remove_a_section_in_use() {
    let world = two_controlled("swap-elsewhere");
    let (code, said) = world.heimr("Boss", &["machine", "rename", "Desk", "Mini"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("heimr machine remove Desk"), "{said}");
    for twice in [false, true] {
        for (old, new) in DESK_AND_MINI_SWAPPED {
            world.works("Desk", &["machine", "rename", old, new, "--yes"]);
        }
        world.put("Desk/name", if twice { "Desk" } else { "Mini" });
        world.works("Desk", &["commit", "--push"]);
        world.agent_runs("Desk");
        world.works("Boss", &["sync"]);
        for (old, new) in [("Desk", "Mini"), ("Mini", "Desk")] {
            let (code, said) = world.heimr("Boss", &["machine", "rename", old, new]);
            assert_eq!(code, 2, "{said}");
            let said = words(&said);
            let told = format!("[machine.{old}] was renamed to [machine.{new}] already, and there is a [machine.{old}] again");
            in_order(&said, &[&told, "heimr fleet status"]);
            assert!(!said.contains("machine remove"), "{said}");
        }
        if twice {
            continue;
        }
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        let trust = said.split("heimr fleet trust Mini SHA256:").nth(1).unwrap();
        let print = format!("SHA256:{}", trust.split_whitespace().next().unwrap());
        world.works("Boss", &["fleet", "trust", "Mini", &print]);
        let (_, said) = world.heimr("Boss", &["fleet", "status"]);
        assert!(!said.contains("not trusted"), "{said}");
    }
}
