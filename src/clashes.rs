use crate::areas::system::{check as system, SECTION};
use crate::base::Shared;
use crate::config::{Config, Desired, RawLayer};
use crate::ctx::Ctx;
use crate::edit::Unsetting;
use crate::reset_look;
use crate::tomlutil::{self, Layer};
use crate::ui;
use anyhow::Result;
use toml_edit::{DocumentMut, Item};

const RESETS: &str = "defaults_reset";

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Place {
    Value {
        layer: Layer,
        path: Vec<String>,
    },
    Reset {
        layer: Layer,
        domain: String,
        key: String,
    },
}

impl Place {
    pub(crate) fn value(layer: Layer, path: &[&str]) -> Place {
        let path = path.iter().map(|k| k.to_string()).collect();
        Place::Value { layer, path }
    }

    fn names(&self) -> Vec<&str> {
        match self {
            Place::Value { path, .. } => path.iter().map(String::as_str).collect(),
            Place::Reset { domain, key, .. } => {
                vec![RESETS, domain, key.strip_prefix('-').unwrap_or(key)]
            }
        }
    }

    pub(crate) fn dotted(&self) -> String {
        let (Place::Value { layer, .. } | Place::Reset { layer, .. }) = self;
        layer.dotted(&self.names())
    }

    fn area(&self) -> &str {
        match self {
            Place::Value { path, .. } => path.first().map_or("", String::as_str),
            Place::Reset { .. } => "defaults",
        }
    }

    fn in_layer(&self, layer: &Layer) -> Vec<Place> {
        let value = |path: &[&str]| Place::value(layer.clone(), path);
        match self {
            Place::Value { path, .. } => {
                let mut path: Vec<&str> = path.iter().map(String::as_str).collect();
                let own = value(&path);
                path.truncate(2);
                path.push("domain");
                let domain = (path[0] == "apps").then(|| value(&path));
                std::iter::once(own).chain(domain).collect()
            }
            Place::Reset { domain, key, .. } => {
                let reset = |key: String| Place::Reset {
                    layer: layer.clone(),
                    domain: domain.clone(),
                    key,
                };
                let default = value(&["defaults", domain, key]);
                vec![reset(key.clone()), reset(format!("-{key}")), default]
            }
        }
    }

    pub(crate) fn item<'a>(&self, doc: &'a DocumentMut) -> Option<&'a Item> {
        let Place::Value { layer, path } = self else {
            return None;
        };
        let (key, above) = path.split_last()?;
        let above: Vec<&str> = above.iter().map(String::as_str).collect();
        tomlutil::nested_ref(tomlutil::layer_table_ref(doc, layer)?, &above)?.get(key)
    }

    pub(crate) fn resets(&self, doc: &DocumentMut) -> bool {
        let Place::Reset { layer, domain, key } = self else {
            return false;
        };
        tomlutil::layer_table_ref(doc, layer)
            .is_some_and(|t| tomlutil::array_has(t, &[RESETS], domain, key))
    }

    pub(crate) fn take(&self, doc: &mut DocumentMut, side: &DocumentMut) -> Result<()> {
        match self {
            Place::Reset { layer, domain, key } if self.resets(side) => {
                tomlutil::push_reset(doc, layer, domain, key)?;
            }
            Place::Reset { layer, domain, key } => {
                if let Some(t) = tomlutil::layer_table_mut(doc, layer, false) {
                    tomlutil::remove_from_array(t, &[RESETS], domain, key);
                }
            }
            Place::Value { layer, path } => {
                let Some((key, above)) = path.split_last() else {
                    return Ok(());
                };
                let above: Vec<&str> = above.iter().map(String::as_str).collect();
                let item = self.item(side).cloned();
                let table = tomlutil::layer_table_mut(doc, layer, item.is_some());
                match (table, item) {
                    (Some(t), Some(item)) => {
                        if let Some(t) = tomlutil::nested_mut(t, &above, true) {
                            tomlutil::put(t, key, item);
                        }
                    }
                    (Some(t), None) => {
                        tomlutil::remove_key(t, &above, key);
                    }
                    (None, _) => {}
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Clash {
    pub(crate) machine: String,
    pub(crate) first: Place,
    pub(crate) second: Place,
    chain: Vec<Layer>,
    pub(crate) says: String,
    meets: String,
}

impl Clash {
    pub(crate) fn at_the_places_of(&self, other: &Clash) -> bool {
        self.first == other.first && self.second == other.second
    }

    pub(crate) fn is(&self, other: &Clash) -> bool {
        self.machine == other.machine && self.at_the_places_of(other)
    }

    fn of_machine(&self, key: &str) -> Place {
        Place::value(Layer::Machine(self.machine.clone()), &[key])
    }

    pub(crate) fn profiles(&self) -> Place {
        self.of_machine("profiles")
    }

    pub(crate) fn decided_by(&self) -> Vec<Place> {
        let places = [&self.first, &self.second];
        let mut all = vec![self.profiles(), self.of_machine("control")];
        for layer in &self.chain {
            let on = places.map(|p| Place::value(layer.clone(), &["manage", p.area()]));
            all.extend(on);
        }
        for layer in &self.chain {
            all.extend(places.iter().flat_map(|p| p.in_layer(layer)));
        }
        all
    }

    pub(crate) fn combined(&self) -> String {
        let machine = match self.machine.as_str() {
            "" => String::new(),
            name => format!(" for {name}"),
        };
        format!("With both changes, {}{machine}.", self.meets)
    }

    fn went_on_from(&self, before: &Clash) -> bool {
        let same = |a: &Place, b: &Place| a.names() == b.names();
        self.machine == before.machine
            && same(&self.first, &before.first)
            && same(&self.second, &before.second)
    }
}

pub(crate) fn of(cfg: &Config, machine: &str) -> Vec<Clash> {
    let chain = cfg.chain_for(machine);
    let Ok(d) = cfg.layered(machine, &chain) else {
        return Vec::new();
    };
    if cfg.controls(machine) {
        return Vec::new();
    }
    let look = Look {
        cfg,
        machine,
        chain,
        d,
    };
    let mut found = look.same_battery_value();
    found.extend(look.set_and_reset());
    found
}

struct Look<'a> {
    cfg: &'a Config,
    machine: &'a str,
    chain: Vec<Layer>,
    d: Desired,
}

impl Look<'_> {
    fn on(&self, area: &str) -> bool {
        self.d.manage.get(area) != Some(&false)
    }

    fn last(&self, holds: &dyn Fn(&RawLayer) -> bool) -> Layer {
        let mut layers = self.chain.iter().rev();
        let found = layers.find(|l| self.cfg.raw_layer(l).is_some_and(holds));
        found.cloned().unwrap_or(Layer::Shared)
    }

    fn same_battery_value(&self) -> Vec<Clash> {
        let clash = |(mine, theirs): (&'static str, &'static str)| {
            let own = self.last(&|raw| raw.system.contains_key(mine));
            let other = self.last(&|raw| raw.headless.contains_key(theirs));
            let meets = format!(
                "[{SECTION}] {mine} in {} and [headless] {theirs} in {} set the same battery value",
                own.label(),
                other.label()
            );
            Clash {
                meets,
                machine: self.machine.to_string(),
                first: Place::value(own, &[SECTION, mine]),
                second: Place::value(other, &["headless", theirs]),
                chain: self.chain.clone(),
                says: system::clash(self.machine, (mine, theirs)),
            }
        };
        system::both_set(&self.d).into_iter().map(clash).collect()
    }

    fn set_and_reset(&self) -> Vec<Clash> {
        if !self.on("defaults") {
            return Vec::new();
        }
        let resets = self.d.defaults_reset.iter();
        let keys = resets.flat_map(|(domain, keys)| keys.iter().map(move |key| (domain, key)));
        keys.flat_map(|(domain, key)| self.setting(domain, key))
            .collect()
    }

    fn setting(&self, domain: &str, key: &str) -> Vec<Clash> {
        let has = |raw: &RawLayer| {
            let keys = raw.defaults_reset.get(domain);
            keys.is_some_and(|keys| keys.iter().any(|k| k == key))
        };
        let reset = self.last(&has);
        let clash = |second: Place, by: String| Clash {
            machine: self.machine.to_string(),
            first: Place::Reset {
                layer: reset.clone(),
                domain: domain.to_string(),
                key: key.to_string(),
            },
            says: self.undone((domain, key), &reset, &by),
            meets: format!(
                "{domain} {key} is reset in {} and set by {by}",
                reset.label()
            ),
            chain: self.chain.clone(),
            second,
        };
        let look = reset_look::undone_by(&self.d, domain, key).filter(|_| self.on("appearance"));
        let look = look.map(|friendly| {
            let layer = self.last(&|raw| raw.appearance.contains_key(friendly));
            let by = format!("[appearance] {friendly} in {}", layer.label());
            clash(Place::value(layer, &["appearance", friendly]), by)
        });
        let apps = self.d.apps.values().filter(|_| self.on("apps"));
        let apps = apps
            .filter(|a| a.domain == domain && a.values.contains_key(key))
            .map(|a| {
                let name = a.name.as_str();
                let holds = |raw: &RawLayer| {
                    let app = raw.apps.get(name);
                    app.is_some_and(|app| app.values.contains_key(key))
                };
                let layer = self.last(&holds);
                let by = format!("[apps.{name}.values] in {}", layer.label());
                clash(Place::value(layer, &["apps", name, "values", key]), by)
            });
        look.into_iter().chain(apps).collect()
    }

    fn undone(&self, (domain, key): (&str, &str), reset: &Layer, by: &str) -> String {
        let what = Unsetting {
            domain,
            key,
            host: false,
            app: None,
        };
        let way = match reset {
            Layer::Base => "take one of the two out".to_string(),
            layer => format!("take the reset out first with `{}`", what.command(layer)),
        };
        format!(
            "machine {}: {domain} {key} is reset in {} and set by {by}, so heimr apply would delete the key and write it again in turn; {way}",
            self.machine,
            reset.label()
        )
    }
}

fn machines(cfg: &Config, this: &str) -> Vec<String> {
    let mut machines = cfg.machine_names();
    if !machines.iter().any(|m| m == this) {
        machines.push(this.to_string());
    }
    machines
}

pub(crate) fn appeared(before: &Config, after: &Config, this: &str) -> Vec<Clash> {
    let known = machines(before, this);
    let old: Vec<Clash> = known.iter().flat_map(|m| of(before, m)).collect();
    let mut now = machines(after, this);
    let left =
        |m: &String| before.root.machine.contains_key(m) && !after.root.machine.contains_key(m);
    now.retain(|m| !left(m));
    let mut new: Vec<Clash> = now.iter().flat_map(|m| of(after, m)).collect();
    new.retain(|clash| {
        let another = !known.contains(&clash.machine);
        !old.iter()
            .any(|o| clash.went_on_from(o) || (another && clash.at_the_places_of(o)))
    });
    new
}

pub(crate) fn refuse_new(ctx: &Ctx, doc: &DocumentMut) -> Result<()> {
    let new = appeared(&ctx.config, &crate::edit::parsed(ctx, doc)?, &ctx.machine);
    if new.is_empty() {
        return Ok(());
    }
    let lines: Vec<&str> = new.iter().map(|c| c.says.as_str()).collect();
    Err(ui::wrong_use(format!(
        "{}\nnothing was changed",
        lines.join("\n")
    )))
}

pub(crate) fn in_doc(doc: &DocumentMut, shared: &Shared) -> Vec<Clash> {
    let mut shown = doc.clone();
    tomlutil::keep_layer_headers(&mut shown);
    let Ok(cfg) = Config::parse(&shown.to_string()) else {
        return Vec::new();
    };
    let cfg = cfg.with_base(shared.clone());
    let mut machines = cfg.machine_names();
    if machines.is_empty() {
        machines.push(String::new());
    }
    machines.iter().flat_map(|m| of(&cfg, m)).collect()
}
