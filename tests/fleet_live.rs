use std::os::unix::fs::PermissionsExt;
use std::process::Command;

const SHIM: &str = "#!/bin/sh\ntarget=\"\"\nwhile [ $# -gt 0 ]; do\n  case \"$1\" in\n    -o) shift 2 ;;\n    --) shift; break ;;\n    -*) shift ;;\n    *) target=\"$1\"; shift ;;\n  esac\ndone\ncase \"$target\" in\n  me@b) HOME=\"$FLEET_B_HOME\" ;;\n  me@nothing) HOME=\"$FLEET_EMPTY_HOME\"; set -- \"$(printf %s \"$*\" | sed -e 's#^sh -lc#sh -c#' -e 's#/opt/homebrew/bin:/usr/local/bin#/nowhere#')\" ;;\n  *) echo \"ssh: Could not resolve hostname $target\" >&2; exit 255 ;;\nesac\nexport HOME\nexport HEIMR_HOME=\"$HOME\"\nexec /bin/zsh -f -c \"$*\"\n";

const CONFIG: &str = "[machine.Here]\n\n[machine.B]\nssh = \"me@b\"\n\n[machine.C]\nssh = \"me@c\"\n\n[machine.D]\nssh = \"me@nothing\"\n\n[manage]\npackages = false\ndock = false\nmenubar = false\nappearance = false\nwallpaper = false\nterminal = false\nsudo = false\nfiles = false\napps = false\n\n[defaults.\"dev.heimr.fleettest\"]\nk = 1\n";

#[test]
fn fleet_reaches_another_mac_through_a_real_shell() {
    let dir = std::env::temp_dir().join(format!("heimr-fleet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let here = dir.join("home-here");
    let b = dir.join("home-b");
    let empty = dir.join("home-empty");
    for home in [&here, &b, &empty] {
        std::fs::create_dir_all(home.join("Developer/cfg dir")).unwrap();
        std::fs::write(home.join("Developer/cfg dir/heimr.toml"), CONFIG).unwrap();
    }
    std::fs::create_dir_all(b.join(".cargo/bin")).unwrap();
    std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_heimr"), b.join(".cargo/bin/heimr")).unwrap();
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("ssh"), SHIM).unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", bin.display());
    let run = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_heimr"))
            .arg("--repo")
            .arg(here.join("Developer/cfg dir"))
            .arg("--machine")
            .arg("Here")
            .arg("--state")
            .arg(dir.join("state.json"))
            .args(args)
            .env("PATH", &path)
            .env("HEIMR_HOME", &here)
            .env("FLEET_B_HOME", &b)
            .env("FLEET_EMPTY_HOME", &empty)
            .env_remove("HEIMR_REPO")
            .env_remove("HEIMR_MACHINE")
            .output()
            .unwrap();
        (
            o.status.code().unwrap_or(-1),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    };
    let (code, out) = run(&["fleet", "status", "--ssh"]);
    assert_eq!(code, 0, "{out}");
    let line = |name: &str| {
        out.lines()
            .find(|l| l.starts_with(name))
            .unwrap_or_else(|| panic!("no row for {name}: {out}"))
            .to_string()
    };
    let row_b = line("B ");
    assert!(
        row_b.split_whitespace().nth(5) == Some("1"),
        "B answers with one new entry: {row_b}\n{out}"
    );
    assert!(line("C ").contains("unreachable"), "{out}");
    assert!(line("D ").contains("heimr is not installed there"), "{out}");
    let (code, out) = run(&["fleet", "plan", "--machines", "B", "--ssh"]);
    assert_eq!(code, 2, "the new entry on B waits for a person: {out}");
    let planned = out
        .lines()
        .find(|l| l.starts_with("B "))
        .unwrap_or_else(|| panic!("no row for B: {out}"));
    assert!(
        planned.split_whitespace().nth(5) == Some("1"),
        "fleet plan counts the new entry as fleet status does: {planned}\n{out}"
    );
    let (code, out) = run(&["fleet", "apply", "--machines", "B", "--yes", "--ssh"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("B  me@b"), "{out}");
    let _ = std::fs::remove_dir_all(&dir);
}
