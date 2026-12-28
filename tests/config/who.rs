use heimr::machines::renames::Renamed;
use heimr::machines::who::{goes_by, renamed, set_up, set_up_without_doubt, still_called, who};
use heimr::names::Group;
use heimr::state::Named;

#[derive(Default)]
struct Mac {
    notes: Vec<Renamed>,
    named: Vec<Named>,
    noted: u64,
}

impl Mac {
    fn after(steps: &str) -> Mac {
        let mut mac = Mac::default();
        for step in steps.split_whitespace() {
            mac.step(step);
        }
        mac
    }

    fn step(&mut self, step: &str) {
        let (what, about) = step.split_once(':').unwrap();
        let (from, to) = about.split_once('>').unwrap_or((about, about));
        match what {
            "owner" => self.named = vec![owner(about)],
            "setup" => self.named = vec![set_up(&self.notes, about)],
            "follow" | "keep" => self.named = renamed(&self.named, &self.notes, (from, to)),
            "gone" => self.notes.retain(|note| note.id != about),
            _ => self.note(what, (from, to)),
        }
    }

    fn note(&mut self, what: &str, (from, to): (&str, &str)) {
        self.noted += 1;
        let order = what.trim_start_matches(char::is_alphabetic).parse();
        self.notes.push(Renamed {
            order: order.unwrap_or(self.noted * 10),
            id: self.noted.to_string(),
            group: match what {
                "profile" => Group::Profile,
                _ => Group::Machine,
            },
            from: from.into(),
            to: to.into(),
        });
        self.notes.sort_by_key(|note| note.order);
    }
}

fn owner(name: &str) -> Named {
    Named {
        name: name.into(),
        ..Named::default()
    }
}

#[test]
fn the_notes_since_the_last_answer_say_who_a_mac_is() {
    let rows = [
        ("", "Desk", "fine"),
        ("note:Desk>Old", "Desk", "Old"),
        ("note:Desk>Old", "Old", "fine"),
        ("note:Desk>Old", "Mini", "fine"),
        ("profile:Desk>Old", "Desk", "fine"),
        ("note:Desk>Old note:Old>Third", "Desk", "Third"),
        ("note:Desk>Old note:Old>Third", "Old", "Third"),
        ("note:Desk>Old note:Desk>Third", "Desk", "Old, Third"),
        ("note:Desk>Old note:Mini>Old note:Old>Third", "Desk", "Old"),
        ("setup:Old note:Mini>Old", "Old", "Old"),
        ("owner:Old", "Old", "fine"),
        ("owner:Old note:Mini>Lab", "Old", "fine"),
        ("owner:Old note:Mini>Old", "Old", "Old"),
        ("owner:Old note:Mini>Old keep:Old", "Old", "fine"),
        ("owner:Desk note:Desk>Old", "Desk", "Old"),
        ("owner:Desk note:Desk>Old", "Old", "fine"),
        ("owner:Desk note:Mini>Old", "Old", "fine"),
        ("note:Mini>Old setup:Old", "Old", "fine"),
        ("setup:Old note:Mini>Old note:Old>Third", "Old", "Old"),
        (
            "note1:Desk>Old follow:Desk>Old note1:Desk>Old",
            "Old",
            "Old",
        ),
        (
            "note1:Desk>Old follow:Desk>Old note1:Desk>Old note2:Old>Desk",
            "Old",
            "Desk",
        ),
        ("setup:Old note:Mini>Old keep:Old", "Old", "fine"),
        ("note:Desk>Old note:Old>Desk", "Desk", "Desk"),
        ("note:Desk>Old setup:Desk", "Desk", "fine"),
        ("note:Desk>Old setup:Desk note:Desk>Third", "Desk", "Third"),
        ("setup:Desk note:Desk>Old note:Old>Desk", "Desk", "fine"),
        ("setup:Desk note:Desk>Old note:Old>Desk", "Old", "Desk"),
        ("setup:Desk note:Desk>Old note:Old>Third", "Old", "Third"),
        ("setup:Desk note:Desk>Old note:Old>Third", "Third", "fine"),
        ("note:Desk>Old keep:Desk", "Desk", "fine"),
        ("note:Desk>Old keep:Desk note:Old>Third", "Desk", "fine"),
        ("note:Desk>Old keep:Desk note:Desk>Third", "Desk", "Third"),
        ("note:Desk>Old follow:Desk>Old", "Old", "fine"),
        ("note:Desk>Old follow:Desk>Old", "Desk", "Old"),
        ("note:Desk>Old follow:Desk>Old", "Mini", "fine"),
        (
            "note:Desk>Old follow:Desk>Old note:Desk>Third",
            "Old",
            "fine",
        ),
        (
            "note:Desk>Old follow:Desk>Old note:Old>Third",
            "Old",
            "Third",
        ),
        (
            "note:Desk>Old follow:Desk>Old note3:Old>Third",
            "Old",
            "Third",
        ),
        ("follow:Desk>Old", "Old", "fine"),
        ("follow:Desk>Old", "Desk", "Old"),
        ("note:Desk>Old follow:Desk>Old gone:1", "Old", "Desk"),
        ("note:Desk>Old follow:Desk>Old gone:1", "Desk", "fine"),
        ("note:Desk>Old keep:Desk gone:1", "Desk", "fine"),
        (
            "note:Desk>Old follow:Desk>Old note:Old>Third follow:Old>Third gone:1",
            "Third",
            "Desk",
        ),
        (
            "note:Desk>Old follow:Desk>Old note:Old>Third follow:Old>Third gone:2",
            "Third",
            "Old",
        ),
        (
            "note:Desk>Old follow:Desk>Old follow:Old>Desk",
            "Desk",
            "fine",
        ),
        (
            "note:Desk>Old follow:Desk>Old follow:Old>Desk",
            "Old",
            "Desk",
        ),
        ("note:Desk>Tmp note:Mini>Desk note:Tmp>Mini", "Desk", "Mini"),
        ("note:Desk>Tmp note:Mini>Desk note:Tmp>Mini", "Mini", "Desk"),
        (
            "setup:Desk note:Desk>Tmp note:Mini>Desk note:Tmp>Mini",
            "Mini",
            "fine",
        ),
    ];
    for (steps, name, told) in rows {
        let mac = Mac::after(steps);
        let doubt = who(&mac.named, &mac.notes, name);
        if let Some(doubt) = &doubt {
            assert!(doubt.names.contains(name), "{steps} as {name}: {doubt:?}");
            assert!(doubt.names.contains(&doubt.now), "{steps}: {doubt:?}");
        }
        let doubt = doubt.map(|doubt| {
            let mut ends = doubt.ends;
            ends.retain(|end| *end != doubt.now);
            ends.insert(0, doubt.now);
            ends.join(", ")
        });
        let said = doubt.as_deref().unwrap_or("fine");
        assert_eq!(said, told, "{steps} as {name}");
    }
}

#[test]
fn a_mac_still_called_by_an_earlier_name_goes_by_the_last_answer() {
    for (steps, name, told) in [
        ("", "Desk", None),
        ("note:Desk>Old", "Desk", None),
        ("note:Desk>Old follow:Desk>Old", "Desk", Some("Old")),
        ("note:Desk>Old follow:Desk>Old", "Mini", None),
        ("note:Desk>Old follow:Desk>Old gone:1", "Desk", Some("Desk")),
        ("note:Desk>Old follow:Desk>Old gone:1", "Old", None),
        (
            "note:Desk>Old follow:Desk>Old follow:Old>Third",
            "Desk",
            Some("Third"),
        ),
    ] {
        let mac = Mac::after(steps);
        let found = goes_by(&mac.named, &mac.notes, name);
        assert_eq!(found, told, "{steps} as {name}");
    }
}

#[test]
fn a_name_counts_as_that_of_the_mac_only_while_its_note_is_there() {
    for (steps, owner, told) in [
        ("", "Desk", "Desk"),
        ("note:Desk>Old follow:Desk>Old", "Old", "Old"),
        ("note:Desk>Old follow:Desk>Old gone:1", "Old", "Desk"),
        ("note:Desk>Old follow:Desk>Old gone:1", "Mini", "Mini"),
        (
            "note:Desk>Old follow:Desk>Old note:Old>Lab follow:Old>Lab note:Lab>Old follow:Lab>Old gone:3",
            "Old",
            "Lab",
        ),
    ] {
        let mac = Mac::after(steps);
        let found = still_called(&mac.named, &mac.notes, owner);
        assert_eq!(found, told, "{steps} as {owner}");
    }
}

#[test]
fn a_mac_in_doubt_is_not_noted_as_set_up() {
    for (steps, name, noted) in [
        ("", "Desk", true),
        ("note:Mini>Desk", "Desk", true),
        ("note:Desk>Old", "Desk", false),
        ("note:Desk>Old note:Old>Desk", "Desk", false),
    ] {
        let mac = Mac::after(steps);
        let found = set_up_without_doubt(&mac.notes, name);
        assert_eq!(found.is_some(), noted, "{steps} as {name}");
        assert!(found.is_none_or(|one| one.knows.len() == mac.notes.len()));
    }
}
