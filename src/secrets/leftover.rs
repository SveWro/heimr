use crate::areas::files;
use crate::secrets::lookup::is_looked_up;
use crate::secrets::template::Template;

pub const MASK: &str = "\u{e000}";
const DOCKER: &str = ".docker/config.json";

struct Login {
    file: &'static str,
    fields: &'static [&'static str],
    what: &'static str,
}

const LOGINS: &[Login] = &[
    Login {
        file: ".aws/credentials",
        fields: &[
            "aws_secret_access_key",
            "aws_session_token",
            "aws_security_token",
        ],
        what: "holds an AWS secret besides the references",
    },
    Login {
        file: ".config/gh/hosts.yml",
        fields: &["oauth_token"],
        what: "holds a GitHub token besides the references",
    },
    Login {
        file: DOCKER,
        fields: &["\"auth\"", "\"identitytoken\"", "\"registrytoken\""],
        what: "holds a registry login besides the references",
    },
    Login {
        file: ".npmrc",
        fields: &["_authtoken", "_password", "_auth"],
        what: "holds an npm login besides the references",
    },
    Login {
        file: ".pypirc",
        fields: &["password"],
        what: "holds a PyPI password besides the references",
    },
];

pub fn only_variables(rel: &str, data: &[u8], fields: &[&str]) -> bool {
    let text = String::from_utf8_lossy(data);
    let mut values = text.lines().filter_map(|line| {
        let first = fields.iter().filter_map(|f| Some((line.find(f)?, f)));
        let (at, field) = first.min()?;
        Some(line[at + field.len()..].trim_start())
    });
    let login = LOGINS.iter().find(|l| l.file == rel);
    values.all(|v| v.strip_prefix([':', '=']).is_some_and(is_looked_up))
        && !login.is_some_and(|l| field_line_shown(&text, l.fields))
}

fn field_shown((line, below): (&str, &str), field: &str) -> bool {
    let lower = line.to_ascii_lowercase();
    let found = lower.match_indices(field).any(|(at, _)| {
        let rest = line[at + field.len()..].trim_start();
        let Some(value) = rest.strip_prefix([':', '=']) else {
            return false;
        };
        if ["", "|", ">", "|-", ">-", "\\"].contains(&value.trim()) {
            return !["", MASK].contains(&below.trim().trim_matches(['"', '\'', ',']))
                && !is_looked_up(below);
        }
        if is_looked_up(value) {
            return false;
        }
        let value = value.trim_start().trim_start_matches(['"', '\'']);
        match value.strip_prefix(MASK) {
            Some(after) => after.starts_with(|c: char| !c.is_whitespace() && !"\"',}".contains(c)),
            None => !value
                .trim_end_matches(['"', '\'', ',', '}'])
                .trim()
                .is_empty(),
        }
    });
    found
}

fn netrc_shown(text: &str) -> bool {
    let mut words = text.split_whitespace();
    while let Some(word) = words.next() {
        if ["password", "account"].contains(&word.to_ascii_lowercase().as_str())
            && words.next().is_some_and(|w| w.trim_matches('"') != MASK)
        {
            return true;
        }
    }
    false
}

fn content_lines<'t>(
    text: &'t str,
    login: impl Fn(&str) -> bool + 't,
) -> impl Iterator<Item = &'t str> {
    text.lines()
        .map(str::trim)
        .filter(move |l| !l.is_empty() && (!l.starts_with('#') || login(l)))
}

fn pgpass_shown(text: &str) -> bool {
    let login = |line: &str| {
        let last = line.rsplit(':').next().unwrap_or_default();
        let name = last.trim_matches(|c: char| !c.is_alphanumeric());
        line.matches(':').count() >= 4 && !name.eq_ignore_ascii_case("password")
    };
    content_lines(text, login).any(|l| l.rsplit(':').next() != Some(MASK))
}

fn docker_shown(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    let field = |name: &str| {
        let name = format!("\"{}\"", name.to_ascii_lowercase());
        let docker = LOGINS.iter().find(|l| l.file == DOCKER);
        docker.is_some_and(|l| l.fields.contains(&name.as_str()))
    };
    match value {
        Value::Object(all) => all.iter().any(|(name, value)| match value {
            Value::String(text) => field(name) && ![MASK, ""].contains(&text.as_str()),
            other => docker_shown(other),
        }),
        Value::Array(all) => all.iter().any(docker_shown),
        _ => false,
    }
}

fn field_line_shown(text: &str, fields: &[&str]) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let deep = |line: &str| line.len() - line.trim_start().len();
    lines.iter().enumerate().any(|(i, line)| {
        let next = lines[i + 1..].iter().find(|l| !l.trim().is_empty());
        let below = next.filter(|l| deep(l) > deep(line)).copied();
        let line = (*line, below.unwrap_or_default());
        fields.iter().any(|f| field_shown(line, f))
    })
}

fn git_login_shown(text: &str) -> bool {
    let login = |line: &str| line.contains("://") && line.contains('@');
    content_lines(text, login).any(|line| {
        let rest = line.split_once("://").map_or(line, |(_, rest)| rest);
        let Some((login, _)) = rest.rsplit_once('@') else {
            return true;
        };
        login
            .split_once(':')
            .map_or(login, |(_, password)| password)
            != MASK
    })
}

pub fn exposed(rel: &str, template: &Template) -> Option<String> {
    let text = template.filled(|_| MASK);
    if let Some(why) = files::key_or_token(text.as_bytes()) {
        let mut lines = text.lines();
        let at = lines.position(|l| files::key_or_token(l.as_bytes()).is_some());
        return Some(match at {
            Some(at) => format!("{why} in line {}, which needs a reference too", at + 1),
            None => why,
        });
    }
    let rel = rel.to_lowercase();
    let shown = match rel.as_str() {
        ".netrc" | "_netrc" => {
            netrc_shown(&text).then_some("holds a password besides the references (netrc)")
        }
        ".pgpass" => {
            pgpass_shown(&text).then_some("holds a database password besides the references")
        }
        ".git-credentials" => {
            git_login_shown(&text).then_some("holds a Git password besides the references")
        }
        _ => LOGINS.iter().find(|l| l.file == rel).and_then(|login| {
            let json = || serde_json::from_str(&text).ok();
            let shown = match (rel == DOCKER).then(json).flatten() {
                Some(value) => docker_shown(&value),
                None => field_line_shown(&text, login.fields),
            };
            shown.then_some(login.what)
        }),
    };
    shown.map(String::from)
}
