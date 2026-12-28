use crate::areas::{appearance, area_writing, entry_value, menubar, terminal, AreaKind, PutBack};
use crate::commands::{same_domain, GLOBAL_NAMES};
use crate::config::Desired;
use crate::ctx::Ctx;
use crate::journal::id_of;
use crate::model::{DockSide, Entry, EntryId};
use crate::state::State;

pub const DOCK: &str = "com.apple.dock";
const SIDES: [DockSide; 2] = [DockSide::Left, DockSide::Right];

pub fn writers(d: &Desired, domain: &str, key: &str) -> Vec<EntryId> {
    let single = |dm: &String| EntryId::Default {
        host: false,
        domain: dm.clone(),
        key: key.to_string(),
    };
    let values = d.defaults.iter().filter(|((dm, host), values)| {
        !host && values.contains_key(key) && same_domain(dm, domain)
    });
    let resets = d
        .defaults_reset
        .iter()
        .filter(|(dm, keys)| keys.iter().any(|k| k == key) && same_domain(dm, domain));
    let apps = d
        .apps
        .values()
        .filter(|a| a.values.contains_key(key) && same_domain(&a.domain, domain));
    let friendly = appearance::KEYS
        .iter()
        .filter(|(_, k)| *k == key && same_domain(appearance::DOMAIN, domain))
        .filter(|(f, _)| d.appearance.contains_key(*f));
    let sides = SIDES.into_iter().filter(|side| {
        let list = d.dock.as_ref().and_then(|dock| match side {
            DockSide::Left => dock.left.as_ref(),
            DockSide::Right => dock.right.as_ref(),
        });
        list.is_some() && side.plist_key() == key && domain == DOCK
    });
    values
        .map(|((dm, _), _)| single(dm))
        .chain(resets.map(|(dm, _)| single(dm)))
        .chain(apps.map(|a| EntryId::AppValue {
            app: a.name.clone(),
            key: key.to_string(),
        }))
        .chain(friendly.map(|(f, _)| EntryId::Appearance(f.to_string())))
        .chain(sides.map(EntryId::Dock))
        .collect()
}

struct Project(Desired);

impl Project {
    fn writes(&self, domain: &str, key: &str) -> bool {
        self.0.defaults_whole.keys().any(|d| same_domain(d, domain))
            || !writers(&self.0, domain, key).is_empty()
            || self.leaves_the_look_to_macos(domain, key)
    }

    fn leaves_the_look_to_macos(&self, domain: &str, key: &str) -> bool {
        self.0.appearance.get("auto_switch") == Some(&toml::Value::Boolean(true))
            && appearance::domain_key("dark") == Some(key)
            && same_domain(appearance::DOMAIN, domain)
    }

    fn decides(&self, domain: &str, key: &str) -> bool {
        self.writes(domain, key) || area_writing(&self.0, domain, key).is_some()
    }
}

pub fn give_way(d: &mut Desired, mut own: Desired) {
    for app in own.apps.values_mut() {
        if let Some(full) = d.apps.get(&app.name) {
            app.domain.clone_from(&full.domain);
        }
    }
    let project = Project(own);
    let own = &project.0;
    for ((domain, host), values) in d.defaults.iter_mut().filter(|((_, host), _)| !host) {
        let kept = own.defaults.get(&(domain.clone(), *host));
        values
            .retain(|k, _| kept.is_some_and(|v| v.contains_key(k)) || !project.decides(domain, k));
    }
    d.defaults.retain(|_, values| !values.is_empty());
    for (domain, keys) in &mut d.defaults_reset {
        let kept = own.defaults_reset.get(domain);
        keys.retain(|k| kept.is_some_and(|v| v.contains(k)) || !project.decides(domain, k));
    }
    d.defaults_reset.retain(|_, keys| !keys.is_empty());
    for app in d.apps.values_mut() {
        let kept = own.apps.get(&app.name);
        let domain = &app.domain;
        app.values.retain(|k, _| {
            kept.is_some_and(|a| a.values.contains_key(k)) || !project.decides(domain, k)
        });
    }
    sections_give_way(d, &project);
}

fn sections_give_way(d: &mut Desired, project: &Project) {
    let own = &project.0;
    d.appearance.retain(|friendly, _| {
        own.appearance.contains_key(friendly)
            || !appearance::domain_key(friendly)
                .is_some_and(|key| project.writes(appearance::DOMAIN, key))
    });
    let kept = own.dock.clone().unwrap_or_default();
    if let Some(dock) = &mut d.dock {
        if kept.left.is_none() && project.writes(DOCK, DockSide::Left.plist_key()) {
            dock.left = None;
        }
        if kept.right.is_none() && project.writes(DOCK, DockSide::Right.plist_key()) {
            dock.right = None;
        }
        if own.dock.is_none() && dock.left.is_none() && dock.right.is_none() {
            d.dock = None;
        }
    }
    if project.writes(menubar::DOMAIN, menubar::LIST) {
        d.hide_extras.retain(|n| own.hide_extras.contains(n));
        d.show_extras.retain(|n| own.show_extras.contains(n));
    }
}

fn place_of(d: &Desired, id: &EntryId) -> Option<(String, String)> {
    let (domain, key) = match id {
        EntryId::Default {
            host: false,
            domain,
            key,
        } => (domain.as_str(), key.as_str()),
        EntryId::AppValue { app, key } => (d.apps.get(app)?.domain.as_str(), key.as_str()),
        EntryId::Appearance(friendly) => (appearance::DOMAIN, appearance::domain_key(friendly)?),
        EntryId::TerminalKey(key) => (terminal::DOMAIN, key.as_str()),
        _ => return None,
    };
    Some((domain.to_string(), key.to_string()))
}

fn names_of(d: &Desired, domain: &str, key: &str) -> Vec<EntryId> {
    let spelled = GLOBAL_NAMES
        .into_iter()
        .filter(|name| *name != domain && same_domain(name, domain));
    let single = std::iter::once(domain)
        .chain(spelled)
        .map(|name| EntryId::Default {
            host: false,
            domain: name.to_string(),
            key: key.to_string(),
        });
    let apps = d.apps.values().filter(|a| same_domain(&a.domain, domain));
    let friendly = appearance::KEYS
        .iter()
        .filter(|(_, k)| *k == key && same_domain(appearance::DOMAIN, domain));
    let terminal = domain == terminal::DOMAIN && terminal::KEYS.contains(&key);
    single
        .chain(apps.map(|a| EntryId::AppValue {
            app: a.name.clone(),
            key: key.to_string(),
        }))
        .chain(friendly.map(|(f, _)| EntryId::Appearance(f.to_string())))
        .chain(terminal.then(|| EntryId::TerminalKey(key.to_string())))
        .collect()
}

pub fn remembered_elsewhere(
    ctx: &Ctx,
    state: &State,
    e: &Entry,
) -> Option<(String, Option<String>)> {
    ctx.config.base.as_ref()?;
    let d = &ctx.desired;
    let (domain, key) = place_of(d, &e.id)?;
    let in_use = |other: &EntryId| match other {
        EntryId::TerminalKey(key) => {
            area_writing(d, terminal::DOMAIN, key) == Some(AreaKind::Terminal)
        }
        _ => entry_value(d, other).is_some(),
    };
    let repo = e.repo_canon();
    names_of(d, &domain, &key)
        .iter()
        .filter(|other| **other != e.id && !in_use(other))
        .find_map(|other| {
            let key = other.key();
            let value = state.last_seen(&key, &repo)?.to_string();
            let settled = state.captured(&key) == Some(repo.as_str());
            let mark = state.taken_back(&key).filter(|_| !settled);
            Some((value, mark.map(String::from)))
        })
}

struct Spot {
    domain: Option<String>,
    keys: Vec<String>,
}

impl Spot {
    fn meets(&self, other: &Spot) -> bool {
        let domain = match (&self.domain, &other.domain) {
            (Some(a), Some(b)) => same_domain(a, b),
            _ => true,
        };
        let whole = self.keys.is_empty() || other.keys.is_empty();
        domain && (whole || self.keys.iter().any(|k| other.keys.contains(k)))
    }
}

fn spot_of(d: &Desired, id: &EntryId) -> Option<Spot> {
    let at = |domain: &str, key: &str| Spot {
        domain: Some(domain.to_string()),
        keys: vec![key.to_string()],
    };
    Some(match id {
        EntryId::Domain(domain) => Spot {
            domain: Some(domain.clone()),
            keys: Vec::new(),
        },
        EntryId::AppValue { app, key } if !d.apps.contains_key(app) => Spot {
            domain: None,
            keys: vec![key.clone()],
        },
        EntryId::Dock(side) => at(DOCK, side.plist_key()),
        EntryId::MenuExtra(_) => at(menubar::DOMAIN, menubar::LIST),
        EntryId::TerminalProfile(_) => at(terminal::DOMAIN, terminal::PROFILES),
        _ => {
            let (domain, key) = place_of(d, id)?;
            at(&domain, &key)
        }
    })
}

fn items_of_one_list(a: &EntryId, b: &EntryId) -> bool {
    matches!(
        (a, b),
        (EntryId::MenuExtra(_), EntryId::MenuExtra(_))
            | (EntryId::TerminalProfile(_), EntryId::TerminalProfile(_))
    )
}

pub fn other_names_known(d: &Desired, state: &State, put: &PutBack) -> Vec<String> {
    let id = &put.entry.id;
    let Some(mut spot) = spot_of(d, id) else {
        return Vec::new();
    };
    if let Some(app) = &put.app {
        spot.domain = Some(app.domain.clone());
    }
    if matches!(id, EntryId::Domain(_)) {
        spot.keys.clone_from(&put.keys);
    }
    let mut names = state.keys();
    names.retain(|name| {
        id_of(name).is_some_and(|other| {
            other != *id
                && !items_of_one_list(&other, id)
                && spot_of(d, &other).is_some_and(|there| there.meets(&spot))
        })
    });
    names.into_iter().collect()
}
