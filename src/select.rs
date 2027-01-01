use crate::config::Config;
use crate::ctx::CONFIG_FILE;
use crate::output::shell_quote;
use crate::ui;

pub fn matches(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    let (mut pi, mut ni) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ni < n.len() {
        match p.get(pi) {
            Some('*') => {
                star = Some((pi, ni));
                pi += 1;
            }
            Some(c) if *c == '?' || *c == n[ni] => {
                pi += 1;
                ni += 1;
            }
            _ => match star {
                Some((sp, sn)) => {
                    pi = sp + 1;
                    ni = sn + 1;
                    star = Some((sp, sn + 1));
                }
                None => return false,
            },
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

pub fn is_pattern(token: &str) -> bool {
    token.starts_with('@') || token.contains(['*', '?'])
}

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(',').map(str::trim).filter(|t| !t.is_empty())
}

pub fn with_profiles(machines: Option<&str>, profiles: &[String]) -> Option<String> {
    let named = profiles
        .iter()
        .map(|p| format!("@{}", p.trim().trim_start_matches('@')));
    let all: Vec<String> = machines
        .map(String::from)
        .into_iter()
        .chain(named)
        .collect();
    (!all.is_empty()).then(|| all.join(","))
}

fn members(cfg: &Config, profile: &str) -> Vec<String> {
    cfg.root
        .machine
        .iter()
        .filter(|(_, raw)| !raw.control && raw.profiles.iter().any(|p| p == profile))
        .map(|(m, _)| m.clone())
        .collect()
}

fn expand(cfg: &Config, token: &str, strict: bool) -> Result<Vec<String>, String> {
    if let Some(profile) = token.strip_prefix('@') {
        if profile.is_empty() {
            return Err("a profile is given without its name".into());
        }
        if !cfg.root.profile.contains_key(profile) {
            let known: Vec<String> = cfg.root.profile.keys().map(|p| format!("@{p}")).collect();
            return Err(if known.is_empty() {
                format!("{CONFIG_FILE} has no profiles, so {token} names no machine")
            } else {
                format!(
                    "{CONFIG_FILE} has no profile {profile}; it contains {}",
                    known.join(", ")
                )
            });
        }
        let found = members(cfg, profile);
        if found.is_empty() {
            return Err(format!("no [machine] section lists the profile {profile}"));
        }
        return Ok(found);
    }
    if token.contains(['*', '?']) {
        let found: Vec<String> = cfg
            .managed_machines()
            .into_iter()
            .filter(|m| matches(token, m))
            .collect();
        if found.is_empty() {
            return Err(format!(
                "{} matches no machine; {CONFIG_FILE} contains {}",
                shell_quote(token),
                cfg.managed_machines().join(", ")
            ));
        }
        return Ok(found);
    }
    if strict && !cfg.root.machine.contains_key(token) {
        return Err(format!(
            "--except names {}, which {CONFIG_FILE} does not contain",
            shell_quote(token)
        ));
    }
    Ok(vec![token.to_string()])
}

fn expand_all(cfg: &Config, text: &str, strict: bool) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for token in tokens(text) {
        for m in expand(cfg, token, strict)? {
            if !out.contains(&m) {
                out.push(m);
            }
        }
    }
    Ok(out)
}

pub fn resolve(
    cfg: &Config,
    machines: Option<&str>,
    except: Option<&str>,
) -> Result<Option<Vec<String>>, String> {
    if machines.is_none() && except.is_none() {
        return Ok(None);
    }
    let picked = match machines {
        Some(text) => expand_all(cfg, text, false)?,
        None => cfg.managed_machines(),
    };
    let left_out = match except {
        Some(text) => expand_all(cfg, text, true)?,
        None => Vec::new(),
    };
    let kept: Vec<String> = picked
        .into_iter()
        .filter(|m| !left_out.contains(m))
        .collect();
    if kept.is_empty() {
        return Err(match machines {
            Some(m) if tokens(m).next().is_none() => "--machines names no machine".into(),
            _ => "--except leaves no machine".into(),
        });
    }
    Ok(Some(kept))
}

pub fn names(
    cfg: &Config,
    machines: Option<&str>,
    except: Option<&str>,
) -> Result<Option<Vec<String>>, i32> {
    resolve(cfg, machines, except).map_err(|why| {
        ui::failure(&ui::Failure {
            what: "Nothing was run".into(),
            why: vec![why],
            commands: Vec::new(),
        });
        2
    })
}

pub fn machines(
    cfg: &Config,
    machines: Option<&str>,
    except: Option<&str>,
) -> Result<Option<String>, i32> {
    names(cfg, machines, except).map(|found| found.map(|list| list.join(",")))
}
