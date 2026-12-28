use heimr::fake::FakeSystem;
use heimr::system::Output;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

pub const SAFARI: &str = "com.apple.Safari";
pub const ORION: &str = "com.kagi.kagimacOS";
pub const MAIL: &str = "com.apple.mail";
pub const EDIT: &str = "com.apple.TextEdit";
pub const CODE: &str = "com.microsoft.VSCode";
pub const TERMINAL: &str = "com.apple.Terminal";
pub const MARKDOWN: &str = "net.daringfireball.markdown";
pub const CHOICES: &str = "/Users/test/Library/Preferences/com.apple.LaunchServices/com.apple.launchservices.secure.plist";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Person {
    Agrees,
    AgreesAfter(u32),
    Keeps,
    KeepsAtOnce,
    Away,
}

pub struct World {
    pub apps: BTreeMap<String, String>,
    pub unnoticed: BTreeMap<String, String>,
    pub opens: BTreeMap<String, String>,
    pub types: BTreeMap<String, String>,
    pub person: Vec<Person>,
    pub sets: Vec<String>,
    pub reads: usize,
    pub broken: bool,
    pub stubborn: bool,
    pub one_choice: bool,
    questions: Vec<(String, String, Person, u32)>,
}

#[derive(Clone)]
pub struct Desk(Arc<Mutex<World>>);

fn owned(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    let own = |(a, b): &(&str, &str)| (a.to_string(), b.to_string());
    pairs.iter().map(own).collect()
}

impl Desk {
    pub fn on(sys: &FakeSystem) -> Desk {
        let world = World {
            apps: owned(&[
                (SAFARI, "/System/Volumes/Preboot/Safari.app"),
                (ORION, "/Applications/Orion.app"),
                (MAIL, "/System/Applications/Mail.app"),
                (EDIT, "/System/Applications/TextEdit.app"),
                (CODE, "/Applications/Visual Studio Code.app"),
                (TERMINAL, "/System/Applications/Utilities/Terminal.app"),
            ]),
            unnoticed: BTreeMap::new(),
            opens: owned(&[
                ("http", SAFARI),
                ("mailto", MAIL),
                ("ssh", TERMINAL),
                ("public.html", SAFARI),
                ("public.plain-text", EDIT),
                (MARKDOWN, EDIT),
            ]),
            types: owned(&[
                ("md", MARKDOWN),
                ("markdown", MARKDOWN),
                ("txt", "public.plain-text"),
                ("html", "public.html"),
            ]),
            person: vec![Person::Agrees],
            sets: Vec::new(),
            reads: 0,
            broken: false,
            stubborn: false,
            one_choice: false,
            questions: Vec::new(),
        };
        let desk = Desk(Arc::new(Mutex::new(world)));
        let at = desk.clone();
        sys.set_program("osascript", move |args| at.answer(args));
        desk
    }

    pub fn change<T>(&self, act: impl FnOnce(&mut World) -> T) -> T {
        act(&mut self.0.lock().unwrap())
    }

    pub fn person(&self, answers: &[Person]) {
        self.change(|w| w.person = answers.to_vec());
    }

    pub fn opens(&self, what: &str, app: &str) {
        self.change(|w| w.opens.insert(what.into(), app.into()));
    }

    pub fn app_for(&self, what: &str) -> String {
        self.change(|w| w.opens.get(what).cloned().unwrap_or_default())
    }

    pub fn sets(&self) -> Vec<String> {
        self.change(|w| w.sets.clone())
    }

    fn answer(&self, args: &[&str]) -> Output {
        let [_, _, "-", verb, asked] = args else {
            return Output::text(1, "", "unexpected call");
        };
        self.change(|w| {
            if w.broken {
                return Output::text(1, "", "execution error: Error: nothing (-2700)\n");
            }
            let asked: Value = serde_json::from_str(asked).unwrap();
            let saw = *verb == "set" && w.request(&asked);
            if *verb == "read" {
                w.reads += 1;
                w.go_on();
            }
            Output::text(0, &w.look(&asked, saw).to_string(), "")
        })
    }
}

impl World {
    fn slot(&self, kind: &Value) -> Option<String> {
        let name = kind[1].as_str().unwrap();
        match kind[0].as_str().unwrap() {
            "scheme" => Some(name.to_string()),
            "extension" => {
                let known = self.types.get(name).cloned();
                Some(known.unwrap_or_else(|| format!("dyn.{name}")))
            }
            _ => self.types.values().find(|t| *t == name).cloned(),
        }
    }

    fn app(&self, id: &str) -> Option<Value> {
        let path = self.apps.get(id)?;
        Some(json!({ "id": id, "path": path }))
    }

    fn request(&mut self, asked: &Value) -> bool {
        let kind = &asked["kinds"][0];
        let slot = self.slot(kind).unwrap();
        let path = asked["path"].as_str().unwrap();
        self.apps.append(&mut self.unnoticed);
        let app = self
            .apps
            .iter()
            .find(|(_, p)| *p == path)
            .unwrap()
            .0
            .clone();
        self.sets.push(format!("{slot} {app}"));
        if kind[0] == "scheme" && slot != "http" {
            if !self.stubborn {
                self.opens.insert(slot, app);
            }
            return false;
        }
        let person = match self.person.len() {
            1 => self.person[0],
            _ => self.person.remove(0),
        };
        if person == Person::Agrees {
            self.take(&slot, &app);
        } else if person != Person::KeepsAtOnce {
            self.questions.push((slot, app, person, 0));
        }
        true
    }

    fn take(&mut self, slot: &str, app: &str) {
        self.opens.insert(slot.to_string(), app.to_string());
        if slot == "http" {
            self.opens.insert("public.html".into(), app.to_string());
        }
        if slot == "public.html" && self.one_choice {
            self.opens.insert("http".into(), app.to_string());
        }
    }

    fn go_on(&mut self) {
        for (slot, app, person, asked) in std::mem::take(&mut self.questions) {
            match person {
                Person::AgreesAfter(n) if asked >= n => self.take(&slot, &app),
                Person::Keeps if asked >= 2 => {}
                _ => self.questions.push((slot, app, person, asked + 1)),
            }
        }
    }

    fn look(&self, asked: &Value, saw: bool) -> Value {
        let see = |kind: &Value| {
            let Some(slot) = self.slot(kind) else {
                return json!({ "known": false });
            };
            let app = self.opens.get(&slot).and_then(|id| self.app(id));
            if kind[0] == "scheme" {
                return json!({ "known": true, "app": app });
            }
            let ext = self.types.iter().rev().find(|(_, t)| **t == slot);
            json!({ "known": true, "type": slot, "extension": ext.map(|e| e.0), "app": app })
        };
        let named = |name: &Value| {
            let name = name.as_str().unwrap().to_lowercase();
            let by_name = |path: &str| {
                let file = path.rsplit('/').next().unwrap().to_lowercase();
                file.trim_end_matches(".app") == name.trim_end_matches(".app")
            };
            let mut all = self.apps.iter();
            let hit = all.find(|(id, path)| id.to_lowercase() == name || by_name(path));
            hit.and_then(|(id, _)| self.app(id))
        };
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        json!({
            "kinds": list(&asked["kinds"]).iter().map(see).collect::<Vec<_>>(),
            "apps": list(&asked["apps"]).iter().map(named).collect::<Vec<_>>(),
            "asking": self.questions.len(),
            "saw": saw,
        })
    }
}
