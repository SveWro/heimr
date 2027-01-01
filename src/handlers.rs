use crate::by_hand;
use crate::ctx::Ctx;
use crate::ui;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const SCRIPT: &str = r#"ObjC.import('AppKit');
ObjC.import('CoreGraphics');
$.NSBundle.bundleWithPath('/System/Library/Frameworks/UniformTypeIdentifiers.framework').load;
const UT = $.NSClassFromString('UTType');
const ws = $.NSWorkspace.sharedWorkspace;
function text(v) { return v.isNil() ? null : ObjC.unwrap(v); }
function appAt(url) {
  if (url.isNil()) return null;
  const path = text(url.path);
  const bundle = $.NSBundle.bundleWithURL(url);
  const id = bundle.isNil() ? null : text(bundle.bundleIdentifier);
  return { id: id || path, path: path };
}
function appCalled(name) {
  const byId = ws.URLForApplicationWithBundleIdentifier(name);
  if (!byId.isNil()) return appAt(byId);
  const path = ws.fullPathForApplication(name);
  return path.isNil() ? null : appAt($.NSURL.fileURLWithPath(path));
}
function typeOf(kind) {
  return kind[0] === 'extension' ? UT.typeWithFilenameExtension(kind[1]) : UT.typeWithIdentifier(kind[1]);
}
function look(kind) {
  if (kind[0] === 'scheme') {
    const url = $.NSURL.URLWithString(kind[1] + '://x');
    return { known: true, app: url.isNil() ? null : appAt(ws.URLForApplicationToOpenURL(url)) };
  }
  const type = typeOf(kind);
  if (type.isNil()) return { known: false };
  const extension = text(type.preferredFilenameExtension);
  const same = extension && UT.typeWithFilenameExtension(extension);
  const back = same && !same.isNil() && text(same.identifier) === text(type.identifier);
  return {
    known: true,
    type: text(type.identifier),
    extension: back ? extension : null,
    app: appAt(ws.URLForApplicationToOpenContentType(type)),
  };
}
function asking() {
  try { return questions(); } catch (e) { return 0; }
}
function questions() {
  const agents = $.NSRunningApplication.runningApplicationsWithBundleIdentifier('com.apple.coreservices.uiagent');
  const pids = {};
  for (let i = 0; i < agents.count; i++) pids[agents.objectAtIndex(i).processIdentifier] = true;
  const list = ObjC.castRefToObject($.CGWindowListCopyWindowInfo($.kCGWindowListOptionOnScreenOnly, 0));
  let count = 0;
  for (let i = 0; i < list.count; i++) {
    if (pids[ObjC.unwrap(list.objectAtIndex(i).objectForKey('kCGWindowOwnerPID'))]) count++;
  }
  return count;
}
let saw = false;
function request(kind, path) {
  const before = asking();
  const url = $.NSURL.fileURLWithPath(path);
  if (kind[0] === 'scheme') {
    ws.setDefaultApplicationAtURLToOpenURLsWithSchemeCompletionHandler(url, kind[1], function () {});
  } else {
    const type = typeOf(kind);
    if (type.isNil()) return;
    ws.setDefaultApplicationAtURLToOpenContentTypeCompletionHandler(url, type, function () {});
  }
  const end = Date.now() + 3000;
  while (Date.now() < end) {
    $.NSRunLoop.currentRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.2));
    const now = look(kind).app;
    if (now && now.path === path) return;
    if (asking() > before) saw = true;
  }
}
function run(argv) {
  const asked = JSON.parse(argv[1]);
  if (argv[0] === 'set') request(asked.kinds[0], asked.path);
  const answer = { kinds: asked.kinds.map(look), apps: (asked.apps || []).map(appCalled) };
  answer.asking = asking();
  answer.saw = saw;
  return JSON.stringify(answer);
}
"#;

const WAIT: u64 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Kind {
    Browser,
    Mail,
    Extension(String),
    Scheme(String),
    Type(String),
}

fn allowed(text: &str, also: &str) -> bool {
    !text.is_empty()
        && text.len() <= 200
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || also.contains(c))
}

impl Kind {
    pub fn parse(text: &str) -> Result<Kind, String> {
        let lower = text.trim().to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix('.') {
            return if allowed(rest, "-_+~") {
                Ok(Kind::Extension(rest.to_string()))
            } else {
                Err(
                    "is not a file extension; macOS goes by the last part of a name, as in .md or .gz"
                        .into(),
                )
            };
        }
        let scheme = lower.strip_suffix("://").or(lower.strip_suffix(':'));
        match (lower.as_str(), scheme) {
            ("browser", _) | (_, Some("http" | "https")) => return Ok(Kind::Browser),
            ("mail", _) | (_, Some("mailto")) => return Ok(Kind::Mail),
            _ => {}
        }
        if let Some(rest) = scheme {
            let starts = rest.starts_with(|c: char| c.is_ascii_alphabetic());
            return if starts && allowed(rest, "+-.") {
                Ok(Kind::Scheme(rest.to_string()))
            } else {
                Err("is not the scheme of a link, as in ssh:".into())
            };
        }
        let parts = lower.split('.').all(|part| !part.is_empty());
        let own = !lower.starts_with("dyn.") && !lower.starts_with('-');
        if lower.contains('.') && parts && own && allowed(&lower, "-.") {
            return Ok(Kind::Type(lower));
        }
        let near = if allowed(&lower, "") {
            format!("; for files write .{lower}, for links {lower}:")
        } else {
            String::new()
        };
        Err(format!(
            "is neither browser nor mail, nor an extension such as .md, a scheme such as ssh: or a type such as public.plain-text{near}"
        ))
    }

    pub fn asks(&self) -> bool {
        !matches!(self, Kind::Mail | Kind::Scheme(_))
    }

    pub fn is_file(&self) -> bool {
        matches!(self, Kind::Extension(_) | Kind::Type(_))
    }

    pub fn label(&self) -> String {
        match self {
            Kind::Browser | Kind::Mail => self.to_string(),
            Kind::Extension(_) | Kind::Type(_) => format!("{self} files"),
            Kind::Scheme(name) => format!("{name} links"),
        }
    }

    fn form(&self) -> [&str; 2] {
        match self {
            Kind::Browser => ["scheme", "http"],
            Kind::Mail => ["scheme", "mailto"],
            Kind::Scheme(name) => ["scheme", name],
            Kind::Extension(name) => ["extension", name],
            Kind::Type(name) => ["type", name],
        }
    }
}

impl std::fmt::Display for Kind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Kind::Browser => f.write_str("browser"),
            Kind::Mail => f.write_str("mail"),
            Kind::Extension(name) => write!(f, ".{name}"),
            Kind::Scheme(name) => write!(f, "{name}:"),
            Kind::Type(name) => f.write_str(name),
        }
    }
}

pub fn app_problem(app: &str) -> Option<&'static str> {
    if app.trim().is_empty() {
        Some("names no app")
    } else if app.chars().any(ui::unprintable) {
        Some("contains control characters")
    } else if app.contains('/') {
        Some("is a path; write the name of the app or its bundle id")
    } else if app.starts_with(['-', '.']) || app.trim() != app || app.len() > 255 {
        Some("is neither the name of an app nor a bundle id")
    } else {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct App {
    pub id: String,
    pub path: String,
}

impl App {
    pub fn name(&self) -> String {
        let file = Path::new(&self.path).file_stem();
        file.map_or_else(|| self.id.clone(), |f| f.to_string_lossy().into_owned())
    }

    pub fn is(&self, other: &App) -> bool {
        self.id.eq_ignore_ascii_case(&other.id)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Seen {
    #[serde(default)]
    pub known: bool,
    #[serde(default, rename = "type")]
    pub type_id: Option<String>,
    #[serde(default)]
    pub extension: Option<String>,
    #[serde(default)]
    pub app: Option<App>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Reading {
    pub kinds: Vec<Seen>,
    #[serde(default)]
    pub apps: Vec<Option<App>>,
    #[serde(default)]
    pub asking: u64,
    #[serde(default)]
    pub saw: bool,
}

pub fn command(verb: &str, asked: &serde_json::Value) -> Vec<String> {
    let words = ["-l", "JavaScript", "-", verb].map(String::from);
    words.into_iter().chain([asked.to_string()]).collect()
}

pub fn asked(kinds: &[Kind], apps: &[String]) -> serde_json::Value {
    let forms: Vec<[&str; 2]> = kinds.iter().map(Kind::form).collect();
    serde_json::json!({ "kinds": forms, "apps": apps })
}

pub fn wanted(kind: &Kind, app: &App) -> serde_json::Value {
    serde_json::json!({ "kinds": [kind.form()], "path": app.path })
}

fn run(ctx: &Ctx, verb: &str, asked: &serde_json::Value, kinds: usize) -> Result<Reading, String> {
    let args = command(verb, asked);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = ctx
        .sys
        .run_input_timeout("osascript", &args, SCRIPT.as_bytes(), WAIT)
        .map_err(|_| "macOS did not answer which app opens what".to_string())?;
    if !out.ok() {
        let said = ui::foreign(out.stderr.lines().next().unwrap_or(""), 200);
        return Err(format!("macOS did not report which app opens what: {said}"));
    }
    serde_json::from_slice::<Reading>(&out.stdout)
        .ok()
        .filter(|r| r.kinds.len() == kinds)
        .ok_or_else(|| "macOS gave no usable answer about default apps".to_string())
}

pub fn read(ctx: &Ctx, kinds: &[Kind], apps: &[String]) -> Result<Reading, String> {
    let mut reading = run(ctx, "read", &asked(kinds, apps), kinds.len())?;
    reading.apps.resize(apps.len(), None);
    if reading.apps.iter().any(Option::is_none) {
        let folders = by_hand::installed_apps(ctx);
        for (found, name) in reading.apps.iter_mut().zip(apps) {
            if found.is_none() {
                *found = in_folders(ctx, &folders, name);
            }
        }
    }
    Ok(reading)
}

pub fn request(ctx: &Ctx, kind: &Kind, app: &App) -> Result<Reading, String> {
    run(ctx, "set", &wanted(kind, app), 1)
}

fn in_folders(ctx: &Ctx, folders: &[PathBuf], name: &str) -> Option<App> {
    let key = by_hand::app_key(name);
    let named = |app: &&PathBuf| {
        app.file_name()
            .is_some_and(|n| by_hand::app_key(&n.to_string_lossy()) == key)
    };
    let with_id = |app: &&PathBuf| {
        by_hand::bundle_id(ctx, app).is_some_and(|id| id.eq_ignore_ascii_case(name))
    };
    let mut all = folders.iter();
    let path = all.find(with_id).or_else(|| folders.iter().find(named))?;
    Some(App {
        id: by_hand::bundle_id(ctx, path)?,
        path: path.to_string_lossy().into_owned(),
    })
}
