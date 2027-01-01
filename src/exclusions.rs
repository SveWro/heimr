use crate::ctx::Ctx;
use crate::layers;
use crate::tomlutil::Layer;

pub struct Listing<'a> {
    pub ctx: &'a Ctx<'a>,
    pub target: &'a Layer,
    pub label: &'a str,
    pub says: &'a dyn Fn(&Layer) -> Option<bool>,
}

pub struct Above {
    pub gone: Vec<Layer>,
    pub note: Option<String>,
    pub wins: bool,
}

fn listed_along(chain: &[Layer], says: &dyn Fn(&Layer) -> Option<bool>) -> bool {
    let decided = chain.iter().rev().find_map(says);
    decided.unwrap_or(false)
}

fn joined(layers: &[&Layer]) -> String {
    let labels: Vec<String> = layers.iter().map(|l| l.label()).collect();
    labels.join(", ")
}

fn verb<'w>(layers: &[&Layer], one: &'w str, more: &'w str) -> &'w str {
    if layers.len() == 1 {
        one
    } else {
        more
    }
}

impl Listing<'_> {
    fn once_listed(&self, layer: &Layer) -> Option<bool> {
        match layer == self.target {
            true => Some(true),
            false => (self.says)(layer),
        }
    }

    fn still_wins(&self, kept: &[&Layer]) -> String {
        format!(
            "{}: {} still {} it and {} on this Mac; removing that would change what other Macs receive. `--to here` changes what this Mac uses",
            self.label,
            joined(kept),
            verb(kept, "excludes", "exclude"),
            verb(kept, "wins", "win"),
        )
    }

    fn others_leave_it_out(&self, layer: &Layer) -> bool {
        let used = |m: &String| self.ctx.config.chain_for(m).contains(layer);
        (self.says)(layer) == Some(false) && self.ctx.other_machines().iter().any(used)
    }

    pub fn profile_stays(&self) -> Option<String> {
        let picked = matches!(self.target, Layer::Profile(_));
        let stays = picked && self.others_leave_it_out(self.target);
        stays.then(|| self.still_wins(&[self.target]))
    }

    pub fn clear_exclusions(&self) -> Above {
        self.clear(&|lists| !lists)
    }

    pub fn clear_all(&self) -> Above {
        self.clear(&|_| true)
    }

    fn clear(&self, wanted: &dyn Fn(bool) -> bool) -> Above {
        let ctx = self.ctx;
        let mut candidates = ctx.above(self.target);
        candidates.retain(|l| (self.says)(l).is_some_and(wanted));
        let mut fixed = candidates.clone();
        fixed.retain(|l| self.others_leave_it_out(l));
        let others = ctx.other_machines();
        let mut chains = vec![ctx.chain()];
        chains.extend(others.iter().map(|m| ctx.config.chain_for(m)));
        let resolve = |stripped: &[Layer]| -> layers::Resolved {
            let left = |l: &Layer| (!stripped.contains(l)).then(|| self.once_listed(l))?;
            let gets = |chain: &Vec<Layer>| listed_along(chain, &left).then(String::new);
            let touched = fixed.iter().map(|l| stripped.contains(l).then(String::new));
            Some(chains.iter().map(gets).chain(touched).collect())
        };
        let watched = others.into_iter().chain(fixed.iter().map(Layer::label));
        let unasked: Vec<(String, bool)> = watched.map(|m| (m, false)).collect();
        let (gone, cleared) = layers::clear(&candidates, &unasked, &resolve);
        let labeled = |labels: &[String], lists: bool| -> Vec<&Layer> {
            let mine = |l: &&Layer| labels.contains(&l.label()) && (self.says)(l) == Some(lists);
            candidates.iter().filter(mine).collect()
        };
        let excluding = labeled(&cleared.kept, false);
        let listing = labeled(&cleared.kept, true);
        let holding = labeled(&cleared.shielded, true);
        Above {
            gone,
            note: match cleared.decides {
                true => Some(self.still_wins(&excluding)),
                false => self.stays(&excluding, &listing, &holding),
            },
            wins: cleared.decides,
        }
    }

    fn stays(
        &self,
        excluding: &[&Layer],
        listing: &[&Layer],
        holding: &[&Layer],
    ) -> Option<String> {
        let mut parts = Vec::new();
        for (layers, one, more) in [
            (excluding, "excludes", "exclude"),
            (listing, "lists", "list"),
        ] {
            if !layers.is_empty() {
                parts.push(format!(
                    "{} also {} it for other Macs and {}",
                    joined(layers),
                    verb(layers, one, more),
                    verb(layers, "remains", "remain")
                ));
            }
        }
        if parts.is_empty() {
            return None;
        }
        if !holding.is_empty() {
            parts.push(format!(
                "{} {} listing it",
                joined(holding),
                verb(holding, "continues", "continue")
            ));
        }
        Some(format!(
            "{}: {}; this Mac still receives it",
            self.label,
            parts.join(", and ")
        ))
    }
}

pub struct Added<'a> {
    pub label: &'a str,
    pub layer: &'a Layer,
    pub lister: Option<&'a Layer>,
    pub cleared: &'a [Layer],
}

impl Added<'_> {
    pub fn changed(&self) -> bool {
        self.lister.is_none() || !self.cleared.is_empty()
    }

    pub fn note(&self) -> String {
        let cleared: Vec<&Layer> = self.cleared.iter().collect();
        let gone = format!("the exclusion in {} has been removed", joined(&cleared));
        let label = self.label;
        match (self.lister, cleared.is_empty()) {
            (None, true) => format!("added {label} to {}", self.layer.label()),
            (None, false) => format!("added {label} to {}; {gone}", self.layer.label()),
            (Some(l), true) => format!("{label}: already listed in {}, nothing added", l.label()),
            (Some(l), false) => format!("{label}: {gone}, and {} lists it already", l.label()),
        }
    }
}
