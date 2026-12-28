use crate::config::Config;
use crate::ctx::{in_git, safe_name, CONFIG_FILE};
use crate::output::shell_quote;
use crate::tomlutil::Layer;
use crate::ui;
use crate::unicode::composed;
use anyhow::Result;

pub const LONGEST: usize = 100;
const RESERVED: [&str; 3] = ["here", "shared", crate::base::LABEL];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Machine,
    Profile,
}

impl Group {
    pub fn key(self) -> &'static str {
        match self {
            Group::Machine => "machine",
            Group::Profile => "profile",
        }
    }

    pub fn folder(self) -> &'static str {
        match self {
            Group::Machine => "machines",
            Group::Profile => "profiles",
        }
    }

    pub fn layer(self, name: &str) -> Layer {
        match self {
            Group::Machine => Layer::Machine(name.to_string()),
            Group::Profile => Layer::Profile(name.to_string()),
        }
    }

    pub fn header(self, name: &str) -> String {
        format!("[{}.{}]", self.key(), toml_edit::Key::new(name))
    }

    pub fn all(self, config: &Config) -> Vec<String> {
        match self {
            Group::Machine => config.machine_names(),
            Group::Profile => config.root.profile.keys().cloned().collect(),
        }
    }

    pub fn has(self, config: &Config, name: &str) -> bool {
        match self {
            Group::Machine => config.root.machine.contains_key(name),
            Group::Profile => config.root.profile.contains_key(name),
        }
    }
}

pub fn folded(name: &str) -> String {
    composed(&safe_name(name)).to_lowercase()
}

pub fn sharing_folder<'a>(known: &[&'a str], machine: &str) -> Option<&'a str> {
    let key = folded(machine);
    let clash = known.iter().find(|name| folded(name) == key)?;
    (!known.contains(&machine)).then_some(*clash)
}

pub fn folder_is_taken(known: &str, machine: &str) -> String {
    format!(
        "{CONFIG_FILE} has {}, and a section for {machine:?} would share the folder machines/{} with it, so heimr adds none; if that section is for another Mac, give this one a different name",
        Group::Machine.header(known),
        safe_name(known)
    )
}

pub fn unusable(name: &str) -> Option<String> {
    let small = name.to_lowercase();
    if name.trim().is_empty() {
        return Some("it is empty".into());
    }
    if name.trim() != name {
        return Some("it starts or ends with a space".into());
    }
    if name.chars().any(ui::unprintable) {
        return Some("it holds a character that cannot be printed".into());
    }
    if name.starts_with('-') {
        return Some("it starts with -, which every command reads as an option".into());
    }
    if name.starts_with('@') || name.contains([',', '*', '?']) {
        return Some(
            "--machines and --except read a leading @, a comma, * and ? as something else".into(),
        );
    }
    if RESERVED.contains(&small.as_str())
        || small.starts_with("machine:")
        || small.starts_with("profile:")
    {
        return Some("--to and the output of heimr use that word for something else".into());
    }
    if in_git(&safe_name(name)) {
        return Some(
            "a folder with that name belongs to Git, so its files would never be committed".into(),
        );
    }
    if name.len() > LONGEST {
        return Some(format!(
            "it is longer than {LONGEST} bytes, and heimr names files after it"
        ));
    }
    None
}

pub fn refuse_options(config: &Config) -> Result<()> {
    for group in [Group::Machine, Group::Profile] {
        let names = group.all(config);
        if let Some(name) = names.iter().find(|name| name.starts_with('-')) {
            anyhow::bail!(
                "{CONFIG_FILE} has {}, and every command reads a name that starts with - as an option; give the section another name",
                group.header(name)
            );
        }
    }
    Ok(())
}

pub fn refuse_unusable(config: &Config, group: Group, name: &str, old: Option<&str>) -> Result<()> {
    let what = group.key();
    if let Some(why) = unusable(name) {
        return Err(ui::wrong_use(format!(
            "{name:?} does not work as the name of a {what}; {why}"
        )));
    }
    if group.has(config, name) {
        return Err(ui::wrong_use(format!(
            "{} is already in {CONFIG_FILE}",
            group.header(name)
        )));
    }
    let key = folded(name);
    let clash = group
        .all(config)
        .into_iter()
        .find(|known| Some(known.as_str()) != old && folded(known) == key);
    if let Some(known) = clash {
        return Err(ui::wrong_use(format!(
            "{} is already in {CONFIG_FILE}, and {name:?} would share the folder {}/{} with it",
            group.header(&known),
            group.folder(),
            safe_name(&known)
        )));
    }
    Ok(())
}

pub fn refuse_stray(config: &Config, group: Group, old: &str, new: Option<&str>) -> Result<()> {
    let of_another = |known: &String| Some(known.as_str()) != new && folded(known) == folded(old);
    if unusable(old).is_some() || group.all(config).iter().any(of_another) {
        return Err(unknown(config, group, old));
    }
    Ok(())
}

pub fn unknown(config: &Config, group: Group, name: &str) -> anyhow::Error {
    let known = group.all(config);
    let known = if known.is_empty() {
        format!("{CONFIG_FILE} has no [{}] sections", group.key())
    } else {
        format!("{CONFIG_FILE} knows {}", known.join(", "))
    };
    ui::not_found(format!(
        "there is no {} {}; {known}",
        group.key(),
        shell_quote(name)
    ))
}

pub fn need(config: &Config, group: Group, name: &str) -> Result<()> {
    match group.has(config, name) {
        true => Ok(()),
        false => Err(unknown(config, group, name)),
    }
}
