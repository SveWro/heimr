use crate::areas::packages::PackageKind;
use crate::areas::AreaKind;
use crate::plistutil;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Plist(plist::Value),
    Absent,
    Present,
    Hash(String),
    List(Vec<String>),
    Manual(Option<String>),
}

impl Val {
    pub fn canon(&self) -> String {
        match self {
            Val::Plist(v) => plistutil::canon(v),
            Val::Absent => "<absent>".into(),
            Val::Present => "present".into(),
            Val::Hash(h) => format!("sha256:{h}"),
            Val::List(l) => format!("list:{}", l.join("\u{1f}")),
            Val::Manual(_) => "by-hand".into(),
        }
    }

    pub fn short(&self) -> String {
        match self {
            Val::Plist(v) => plistutil::short(v),
            Val::Absent => "absent".into(),
            Val::Present => "present".into(),
            Val::Hash(h) => format!("sha256 {}", &h[..8.min(h.len())]),
            Val::List(l) => crate::output::n(l.len(), "entry", "entries"),
            Val::Manual(_) => "installed by hand".into(),
        }
    }
}

pub fn canon_opt(v: &Option<Val>) -> String {
    match v {
        Some(v) => v.canon(),
        None => "<absent>".into(),
    }
}

pub fn short_opt(v: &Option<Val>) -> String {
    match v {
        Some(v) => v.short(),
        None => "absent".into(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Versions {
    pub installed: String,
    pub available: String,
    pub outdated: bool,
    pub held: bool,
    pub updates_itself: bool,
    #[serde(skip)]
    pub brew_pinned: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needs: Option<String>,
}

impl Versions {
    pub fn newer(&self) -> Option<String> {
        if !self.outdated {
            return None;
        }
        let shown = |v: &str| v.split(',').next().unwrap_or(v).to_string();
        Some(if self.held {
            format!(
                "pinned at {}, {} available",
                shown(&self.installed),
                shown(&self.available)
            )
        } else {
            format!(
                "{} installed, {} available",
                shown(&self.installed),
                shown(&self.available)
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    Domain,
    File,
    List,
    Setting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DockSide {
    Left,
    Right,
}

impl DockSide {
    pub fn name(self) -> &'static str {
        match self {
            DockSide::Left => "left",
            DockSide::Right => "right",
        }
    }

    pub fn plist_key(self) -> &'static str {
        match self {
            DockSide::Left => "persistent-apps",
            DockSide::Right => "persistent-others",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum EntryId {
    File(String),
    TouchId,
    Package(PackageKind, String),
    Toolchain(String),
    Default {
        host: bool,
        domain: String,
        key: String,
    },
    Domain(String),
    AppValue {
        app: String,
        key: String,
    },
    Appearance(String),
    MenuExtra(String),
    TerminalProfile(String),
    TerminalKey(String),
    Dock(DockSide),
    Wallpaper,
    Headless(String),
}

impl EntryId {
    pub fn area(&self) -> AreaKind {
        match self {
            EntryId::File(_) => AreaKind::Files,
            EntryId::TouchId => AreaKind::Sudo,
            EntryId::Package(..) | EntryId::Toolchain(_) => AreaKind::Packages,
            EntryId::Default { .. } | EntryId::Domain(_) => AreaKind::Defaults,
            EntryId::AppValue { .. } => AreaKind::Apps,
            EntryId::Appearance(_) => AreaKind::Appearance,
            EntryId::MenuExtra(_) => AreaKind::Menubar,
            EntryId::TerminalProfile(_) | EntryId::TerminalKey(_) => AreaKind::Terminal,
            EntryId::Dock(_) => AreaKind::Dock,
            EntryId::Wallpaper => AreaKind::Wallpaper,
            EntryId::Headless(_) => AreaKind::Headless,
        }
    }

    pub fn parse(area: AreaKind, text: &str) -> Option<EntryId> {
        let owned = |s: &str| s.to_string();
        Some(match area {
            AreaKind::Files => EntryId::File(owned(text)),
            AreaKind::Sudo => match text {
                "touch_id" => EntryId::TouchId,
                _ => return None,
            },
            AreaKind::Packages => match text.strip_prefix("rustup/") {
                Some(name) => EntryId::Toolchain(owned(name)),
                None => {
                    let (kind, name) = text.split_once('/')?;
                    EntryId::Package(PackageKind::parse(kind)?, owned(name))
                }
            },
            AreaKind::Defaults => match text.strip_prefix("whole:") {
                Some(domain) => EntryId::Domain(owned(domain)),
                None => {
                    let (host, rest) = match text.strip_prefix("host:") {
                        Some(rest) => (true, rest),
                        None => (false, text),
                    };
                    let (domain, key) = rest.split_once('/')?;
                    EntryId::Default {
                        host,
                        domain: owned(domain),
                        key: owned(key),
                    }
                }
            },
            AreaKind::Apps => {
                let (app, key) = text.split_once('/')?;
                EntryId::AppValue {
                    app: owned(app),
                    key: owned(key),
                }
            }
            AreaKind::Appearance => EntryId::Appearance(owned(text)),
            AreaKind::Menubar => EntryId::MenuExtra(owned(text.strip_prefix("extra/")?)),
            AreaKind::Terminal => match text.strip_prefix("profile/") {
                Some(name) => EntryId::TerminalProfile(owned(name)),
                None => EntryId::TerminalKey(owned(text.strip_prefix("key/")?)),
            },
            AreaKind::Dock => match text {
                "left" => EntryId::Dock(DockSide::Left),
                "right" => EntryId::Dock(DockSide::Right),
                _ => return None,
            },
            AreaKind::Wallpaper => match text {
                "desktop" => EntryId::Wallpaper,
                _ => return None,
            },
            AreaKind::Headless => {
                if !crate::areas::headless::KEYS.contains(&text) {
                    return None;
                }
                EntryId::Headless(owned(text))
            }
        })
    }

    pub fn key(&self) -> String {
        format!("{}/{}", self.area(), self)
    }

    pub fn package(&self) -> Option<(PackageKind, &str)> {
        match self {
            EntryId::Package(kind, name) => Some((*kind, name)),
            _ => None,
        }
    }

    pub fn package_of(&self, kind: PackageKind) -> Option<&str> {
        match self {
            EntryId::Package(k, name) if *k == kind => Some(name),
            _ => None,
        }
    }

    fn text(&self) -> String {
        match self {
            EntryId::File(rel) => rel.clone(),
            EntryId::TouchId => "touch_id".into(),
            EntryId::Package(kind, name) => format!("{}/{name}", kind.name()),
            EntryId::Toolchain(name) => format!("rustup/{name}"),
            EntryId::Default { host, domain, key } => {
                format!("{}{domain}/{key}", if *host { "host:" } else { "" })
            }
            EntryId::Domain(domain) => format!("whole:{domain}"),
            EntryId::AppValue { app, key } => format!("{app}/{key}"),
            EntryId::Appearance(key) | EntryId::Headless(key) => key.clone(),
            EntryId::MenuExtra(name) => format!("extra/{name}"),
            EntryId::TerminalProfile(name) => format!("profile/{name}"),
            EntryId::TerminalKey(key) => format!("key/{key}"),
            EntryId::Dock(side) => side.name().into(),
            EntryId::Wallpaper => "desktop".into(),
        }
    }
}

impl std::fmt::Display for EntryId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.pad(&self.text())
    }
}

impl PartialEq<str> for EntryId {
    fn eq(&self, other: &str) -> bool {
        self.text() == other
    }
}

impl PartialEq<&str> for EntryId {
    fn eq(&self, other: &&str) -> bool {
        self.text() == *other
    }
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub id: EntryId,
    pub label: String,
    pub display: Option<String>,
    pub repo: Option<Val>,
    pub mac: Option<Val>,
    pub needs_root: bool,
    pub note: Option<String>,
    pub unreadable: Option<Unreadable>,
    pub versions: Option<Versions>,
}

impl Entry {
    pub fn area(&self) -> AreaKind {
        self.id.area()
    }
    pub fn key(&self) -> String {
        self.id.key()
    }
    pub fn repo_canon(&self) -> String {
        canon_opt(&self.repo)
    }
    pub fn mac_canon(&self) -> String {
        canon_opt(&self.mac)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    InSync,
    Apply,
    Capture,
    Conflict,
    New,
    Unmanaged,
    Unreadable,
}

pub fn classify(e: &Entry, last: Option<&str>) -> Status {
    if e.unreadable.is_some() {
        return Status::Unreadable;
    }
    if e.repo.is_none() {
        return Status::Unmanaged;
    }
    let repo = e.repo_canon();
    let mac = e.mac_canon();
    match last {
        None => {
            if repo == mac {
                Status::InSync
            } else {
                Status::New
            }
        }
        Some(l) => match (repo == l, mac == l) {
            (true, true) => Status::InSync,
            (false, true) => Status::Apply,
            (true, false) => Status::Capture,
            (false, false) => {
                if repo == mac {
                    Status::InSync
                } else {
                    Status::Conflict
                }
            }
        },
    }
}
