use crate::areas::defaults::{try_read_domain, UNREADABLE};
use crate::areas::headless::flag;
use crate::areas::{self, Area, AreaKind, Done, FollowUp};
use crate::ctx::Ctx;
use crate::model::{Entry, EntryId, Unreadable, Val};
use crate::plistutil;
use crate::tomlutil::{self, Layer};
use anyhow::{anyhow, Result};
use plist::Value;
use toml_edit::{DocumentMut, TableLike};

pub struct Appearance;

pub const DOMAIN: &str = "NSGlobalDomain";

pub const ACCENTS: [(&str, i64); 8] = [
    ("graphite", -1),
    ("red", 0),
    ("orange", 1),
    ("yellow", 2),
    ("green", 3),
    ("blue", 4),
    ("purple", 5),
    ("pink", 6),
];

pub const HIGHLIGHTS: [(&str, &str); 8] = [
    ("graphite", "0.847059 0.847059 0.862745 Graphite"),
    ("red", "1.000000 0.733333 0.721569 Red"),
    ("orange", "1.000000 0.874510 0.701961 Orange"),
    ("yellow", "1.000000 0.937255 0.690196 Yellow"),
    ("green", "0.752941 0.964706 0.678431 Green"),
    ("blue", "0.698039 0.843137 1.000000 Blue"),
    ("purple", "0.968627 0.831373 1.000000 Purple"),
    ("pink", "1.000000 0.749020 0.823529 Pink"),
];

pub const SCROLLBARS: [&str; 3] = ["WhenScrolling", "Automatic", "Always"];

pub const KEYS: [(&str, &str); 7] = [
    ("dark", "AppleInterfaceStyle"),
    ("auto_switch", "AppleInterfaceStyleSwitchesAutomatically"),
    ("accent", "AppleAccentColor"),
    ("highlight", "AppleHighlightColor"),
    ("icon_theme", "AppleIconAppearanceTheme"),
    ("icon_tint", "AppleIconAppearanceTintColor"),
    ("scrollbars", "AppleShowScrollBars"),
];

pub fn domain_key(friendly: &str) -> Option<&'static str> {
    KEYS.iter().find(|(f, _)| *f == friendly).map(|(_, k)| *k)
}

pub fn takes(friendly: &str) -> &'static str {
    match friendly {
        "accent" => {
            "multicolor, graphite, red, orange, yellow, green, blue, purple or pink"
        }
        "highlight" => {
            "default, graphite, red, orange, yellow, green, blue, purple, pink or the raw value of macOS"
        }
        "icon_theme" => "default or the name of a style as macOS writes it, such as RegularDark",
        "icon_tint" => "default or the name of a tint as macOS writes it, such as Purple",
        "scrollbars" => "WhenScrolling, Automatic, Always or default",
        _ => "true or false",
    }
}

pub fn to_plist(friendly: &str, v: &toml::Value) -> Result<Val> {
    Ok(match (friendly, v) {
        ("highlight" | "icon_theme" | "icon_tint" | "scrollbars", toml::Value::String(s))
            if s == "default" =>
        {
            Val::Absent
        }
        ("dark", toml::Value::Boolean(true)) => Val::Plist(Value::String("Dark".into())),
        ("dark", toml::Value::Boolean(false)) => Val::Absent,
        ("auto_switch", toml::Value::Boolean(true)) => Val::Plist(Value::Boolean(true)),
        ("auto_switch", toml::Value::Boolean(false)) => Val::Absent,
        ("accent", toml::Value::String(s)) => {
            let s = s.to_lowercase();
            if s == "multicolor" {
                Val::Absent
            } else {
                let (_, n) = ACCENTS
                    .iter()
                    .find(|(name, _)| *name == s)
                    .ok_or_else(|| anyhow!("appearance accent {s:?}: use graphite, red, orange, yellow, green, blue, purple, pink or multicolor"))?;
                Val::Plist(Value::Integer((*n).into()))
            }
        }
        ("accent", toml::Value::Integer(i)) => Val::Plist(Value::Integer((*i).into())),
        ("highlight", toml::Value::String(s)) => {
            if s.contains(' ') {
                Val::Plist(Value::String(s.clone()))
            } else {
                let (_, raw) = HIGHLIGHTS
                    .iter()
                    .find(|(name, _)| *name == s.to_lowercase())
                    .ok_or_else(|| {
                        anyhow!("appearance highlight {s:?}: use a color name or the raw value")
                    })?;
                Val::Plist(Value::String((*raw).into()))
            }
        }
        ("scrollbars", toml::Value::String(s)) => {
            if !SCROLLBARS.contains(&s.as_str()) {
                anyhow::bail!(
                    "appearance scrollbars {s:?}: use WhenScrolling, Automatic or Always"
                );
            }
            Val::Plist(Value::String(s.clone()))
        }
        ("icon_theme" | "icon_tint", toml::Value::String(s)) => {
            Val::Plist(Value::String(s.clone()))
        }
        (k, other) => anyhow::bail!(
            "appearance {k}: unexpected value {}",
            plistutil::shown_toml(other)
        ),
    })
}

pub fn to_friendly(friendly: &str, v: Option<&Value>) -> Option<toml_edit::Value> {
    match (friendly, v) {
        ("dark", Some(Value::String(s))) => Some(toml_edit::Value::from(s == "Dark")),
        ("dark", _) => Some(toml_edit::Value::from(false)),
        ("auto_switch", None) => Some(toml_edit::Value::from(false)),
        ("auto_switch", v) => flag(v).map(toml_edit::Value::from),
        ("accent", Some(Value::Integer(i))) => {
            let n = i.as_signed()?;
            Some(match ACCENTS.iter().find(|(_, x)| *x == n) {
                Some((name, _)) => toml_edit::Value::from(*name),
                None => toml_edit::Value::from(n),
            })
        }
        ("accent", None) => Some(toml_edit::Value::from("multicolor")),
        ("highlight", Some(Value::String(s))) => Some(
            match HIGHLIGHTS.iter().find(|(_, raw)| *raw == s.as_str()) {
                Some((name, _)) => toml_edit::Value::from(*name),
                None => toml_edit::Value::from(s.as_str()),
            },
        ),
        (_, Some(Value::String(s))) => Some(toml_edit::Value::from(s.as_str())),
        ("highlight" | "icon_theme" | "icon_tint" | "scrollbars", None) => {
            Some(toml_edit::Value::from("default"))
        }
        _ => None,
    }
}

fn on_mac(friendly: &str, dict: &plist::Dictionary) -> Option<Val> {
    let key = domain_key(friendly)?;
    let v = dict.get(key);
    match (friendly, flag(v)) {
        ("auto_switch", Some(on)) => on.then_some(Val::Plist(Value::Boolean(true))),
        _ => v.cloned().map(Val::Plist),
    }
}

fn has_key(t: &dyn TableLike, key: &str) -> bool {
    tomlutil::nested_ref(t, &["appearance"])
        .map(|a| a.contains_key(key))
        .unwrap_or(false)
}

impl Area for Appearance {
    fn kind(&self) -> AreaKind {
        AreaKind::Appearance
    }

    fn entries(&self, ctx: &Ctx) -> Result<Vec<Entry>> {
        if ctx.desired.appearance.is_empty() {
            return Ok(self.undeclared(ctx));
        }
        let mut out = Vec::new();
        let read = try_read_domain(ctx.sys, DOMAIN, false);
        let dict = read.clone().unwrap_or_default();
        for (friendly, tv) in &ctx.desired.appearance {
            let Some(key) = domain_key(friendly) else {
                crate::ui::warn(&format!(
                    "appearance: unknown setting {friendly:?}, skipped"
                ));
                continue;
            };
            let repo = to_plist(friendly, tv)?;
            out.push(Entry {
                id: EntryId::Appearance(friendly.clone()),
                label: format!("appearance {friendly}"),
                display: None,
                repo: Some(repo),
                mac: on_mac(friendly, &dict),
                needs_root: false,
                note: Some(match read {
                    Some(_) => key.to_string(),
                    None => format!("{key}, {UNREADABLE}"),
                }),
                unreadable: read.is_none().then_some(Unreadable::Domain),
                versions: None,
            });
        }
        Ok(out)
    }

    fn undeclared(&self, ctx: &Ctx) -> Vec<Entry> {
        let Some(dict) = try_read_domain(ctx.sys, DOMAIN, false) else {
            return Vec::new();
        };
        KEYS.iter()
            .filter(|(friendly, _)| !ctx.desired.appearance.contains_key(*friendly))
            .map(|(friendly, key)| Entry {
                id: EntryId::Appearance(friendly.to_string()),
                label: format!("appearance {friendly}"),
                display: None,
                repo: None,
                mac: on_mac(friendly, &dict),
                needs_root: false,
                note: Some(key.to_string()),
                unreadable: None,
                versions: None,
            })
            .collect()
    }

    fn describe(&self, _ctx: &Ctx, e: &Entry) -> String {
        let EntryId::Appearance(friendly) = &e.id else {
            return "?".into();
        };
        let key = domain_key(friendly).unwrap_or("?");
        match (friendly.as_str(), &e.repo) {
            ("dark", Some(Val::Absent)) => "System Events: set dark mode to false".into(),
            ("dark", _) => "System Events: set dark mode to true".into(),
            (_, Some(Val::Absent)) => format!("defaults delete {DOMAIN} {key}"),
            (_, Some(Val::Plist(v))) => match plistutil::write_flag(v) {
                Some((flag, val)) => format!(
                    "defaults write {DOMAIN} {key} {flag} {}",
                    crate::output::shell_quote(&val)
                ),
                None => "?".into(),
            },
            _ => "?".into(),
        }
    }

    fn apply(&self, ctx: &Ctx, sel: &[&Entry]) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let EntryId::Appearance(friendly) = &e.id else {
                continue;
            };
            let Some(key) = domain_key(friendly) else {
                continue;
            };
            if friendly == "dark" {
                let want = !matches!(e.repo, Some(Val::Absent));
                let script = format!(
                    "tell application \"System Events\" to tell appearance preferences to set dark mode to {want}"
                );
                let live = areas::system_events(ctx.sys, &script);
                if let Err(why) = live {
                    let out = if want {
                        ctx.sys
                            .run("defaults", &["write", DOMAIN, key, "-string", "Dark"])?
                    } else {
                        ctx.sys.run("defaults", &["delete", DOMAIN, key])?
                    };
                    if !out.ok() {
                        done.notes
                            .push(format!("{}: {}", e.label, out.stderr.trim()));
                        continue;
                    }
                    done.followups.push(FollowUp::Note(format!(
                        "Dark mode was written to defaults only ({why}); log out to apply it."
                    )));
                }
                done.keys.push(e.key());
                continue;
            }
            let out = match &e.repo {
                Some(Val::Absent) => ctx.sys.run("defaults", &["delete", DOMAIN, key])?,
                Some(Val::Plist(v)) => {
                    let Some((flag, val)) = plistutil::write_flag(v) else {
                        continue;
                    };
                    ctx.sys
                        .run("defaults", &["write", DOMAIN, key, flag, &val])?
                }
                _ => continue,
            };
            if out.ok() {
                done.keys.push(e.key());
                done.followups.push(FollowUp::ActivateSettings);
                done.followups.push(FollowUp::Note(
                    "Apps opened from now on use the new appearance; log out and back in to apply it to every app.".into(),
                ));
            } else {
                done.notes
                    .push(format!("{}: {}", e.label, out.stderr.trim()));
            }
        }
        Ok(done)
    }

    fn destination(
        &self,
        ctx: &Ctx,
        doc: &DocumentMut,
        e: &Entry,
        to: Option<&Layer>,
    ) -> Option<Layer> {
        let EntryId::Appearance(friendly) = &e.id else {
            return None;
        };
        Some(areas::place(ctx, doc, to, &|t| has_key(t, friendly)))
    }

    fn capture(
        &self,
        ctx: &Ctx,
        doc: &mut DocumentMut,
        sel: &[&Entry],
        to: Option<&Layer>,
    ) -> Result<Done> {
        let mut done = Done::default();
        for e in sel {
            let EntryId::Appearance(friendly) = &e.id else {
                continue;
            };
            let mac = match &e.mac {
                Some(Val::Plist(v)) => Some(v),
                _ => None,
            };
            let layer = areas::place(ctx, doc, to, &|t| has_key(t, friendly));
            let Some(v) = to_friendly(friendly, mac) else {
                done.notes.push(format!(
                    "{}: the Mac's value has no form heimr can store; left as is",
                    e.label
                ));
                continue;
            };
            let lt = tomlutil::layer_table_mut(doc, &layer, true)
                .ok_or_else(|| anyhow!("cannot open layer {}", layer.label()))?;
            let at = tomlutil::nested_mut(lt, &["appearance"], true)
                .ok_or_else(|| anyhow!("[appearance] is not a table"))?;
            tomlutil::put(at, friendly, toml_edit::Item::Value(v));
            let gone = mac.and(domain_key(friendly));
            let gone = gone.and_then(|key| areas::end_reset(lt, &layer, (DOMAIN, key)));
            done.notes.extend(gone);
            let cleared = areas::clear_above(ctx, doc, &layer, &e.id, &|t| {
                tomlutil::remove_key(t, &["appearance"], friendly)
            });
            let others = areas::elsewhere(ctx, doc, &|t| has_key(t, friendly));
            done.notes.extend(areas::layering_notes(
                ctx, &e.label, &layer, &cleared, &others,
            ));
            done.keys.push(e.key());
        }
        Ok(done)
    }
}
