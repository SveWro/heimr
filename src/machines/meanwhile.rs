use super::past::{new_name, sections};
use crate::config::Config;
use crate::names::Group;
use crate::output::quoted_names;
use toml_edit::DocumentMut;

pub struct Sides<'a> {
    pub upstream: &'a str,
    pub base: &'a str,
    pub ours: &'a str,
    pub theirs: &'a str,
}

struct Renamed {
    group: Group,
    old: String,
    new: String,
    here: bool,
}

impl Sides<'_> {
    fn docs(&self) -> Option<[DocumentMut; 3]> {
        let [base, ours, theirs] = [self.base, self.ours, self.theirs].map(|t| t.parse().ok());
        Some([base?, ours?, theirs?])
    }

    fn renamed(&self) -> Vec<Renamed> {
        let Some([base, ours, theirs]) = self.docs() else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (here, side, other) in [(false, &ours, &theirs), (true, &theirs, &ours)] {
            for group in [Group::Machine, Group::Profile] {
                let (left, changed) = (sections(group, side), sections(group, other));
                let both = |(old, was): &(String, toml::Value)| {
                    !left.contains_key(old) && changed.get(old).is_some_and(|now| now != was)
                };
                for (old, _) in sections(group, &base).into_iter().filter(both) {
                    let new = new_name(group, &base, side, &old);
                    found.extend(new.map(|new| Renamed {
                        group,
                        old,
                        new,
                        here,
                    }));
                }
            }
        }
        found
    }

    pub fn way_out(&self, machine: &str, conflicts: usize) -> Option<String> {
        let renamed = self.renamed();
        let here = renamed.first()?.here;
        if renamed.iter().any(|r| r.here != here) {
            return None;
        }
        let mut steps: Vec<String> = renamed
            .iter()
            .map(|r| r.steps(self.upstream, machine))
            .collect();
        if conflicts > renamed.len() {
            steps.push("That choice decides the other entries above as well.".to_string());
        }
        Some(steps.join("\n"))
    }

    pub fn missing_profiles(&self, combined: &Config) -> String {
        let Some([base, ours, theirs]) = self.docs() else {
            return String::new();
        };
        let known = &combined.root.profile;
        let mut said = String::new();
        for (machine, raw) in &combined.root.machine {
            for profile in raw.profiles.iter().filter(|p| !known.contains_key(*p)) {
                let new = |side| new_name(Group::Profile, &base, side, profile);
                let kept_here = sections(Group::Profile, &theirs).contains_key(profile);
                let renamed = if kept_here { new(&ours) } else { new(&theirs) };
                said.push('\n');
                said.push_str(&match (kept_here, renamed) {
                    (true, Some(new)) => renamed_there(self.upstream, profile, &new),
                    (true, None) => gone_there(self.upstream, profile, machine),
                    (false, Some(new)) => renamed_here(self.upstream, profile, &new),
                    (false, None) => gone_here(self.upstream, profile),
                });
            }
        }
        said
    }
}

impl Renamed {
    fn steps(&self, upstream: &str, machine: &str) -> String {
        let (old, new) = (self.group.header(&self.old), self.group.header(&self.new));
        let layer = self.group.layer(&self.new).label();
        if self.here {
            return format!(
                "{old} looks renamed to {new} by this Mac's commits. `heimr sync --prefer local` keeps the new name and leaves out what {upstream} changed in {old}, so set that again in {layer} afterwards."
            );
        }
        let follow = if self.group == Group::Machine && self.old == machine {
            format!(
                ", and `{}` takes the name on this Mac",
                super::rename::follow_command(&self.old, &self.new)
            )
        } else {
            String::new()
        };
        format!(
            "{old} looks renamed to {new} on {upstream}. `heimr sync --prefer remote` takes the new name and leaves out what this Mac's commits changed in {old}{follow}. Set those values again in {layer} before the next heimr apply."
        )
    }
}

fn renamed_there(upstream: &str, old: &str, new: &str) -> String {
    format!(
        "the profile {old} looks renamed to {new} on {upstream}; `heimr profile rename {}` does the same here, and then `heimr commit --push` succeeds",
        quoted_names(&[old, new])
    )
}

fn gone_there(upstream: &str, profile: &str, machine: &str) -> String {
    format!(
        "{upstream} no longer has the profile {profile}; `heimr profile unassign {}` takes it from {machine}, and then `heimr commit --push` succeeds",
        quoted_names(&[profile, machine])
    )
}

fn renamed_here(upstream: &str, old: &str, new: &str) -> String {
    format!(
        "{upstream} assigned the profile {old}, which appears to be renamed to {new} here; `heimr profile rename {}` reverts the rename, and after `heimr commit --push` it works again",
        quoted_names(&[new, old])
    )
}

fn gone_here(upstream: &str, profile: &str) -> String {
    format!(
        "{upstream} assigned the profile {profile}, which this Mac's commits removed; `heimr profile add {}` restores the section without content, and then `heimr commit --push` succeeds",
        quoted_names(&[profile])
    )
}
