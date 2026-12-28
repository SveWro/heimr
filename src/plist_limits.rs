use plist::stream::{Event, Reader};
use plist::Value;
use std::io::Cursor;

const MOST_LEVELS: usize = 128;
const MANY_VALUES: usize = 1_000_000;
const MUCH_DATA: usize = 64 * 1024 * 1024;

pub const NOT_READABLE: &str = "is not a readable plist";
const TOO_DEEP: &str =
    "nests its values more than 128 levels deep, and heimr does not read such a file";
const TOO_LARGE: &str = "unfolds to far more than it holds, and heimr does not read such a file";

struct Room {
    levels: usize,
    values: usize,
    data: usize,
}

impl Room {
    fn of(size: usize) -> Self {
        Room {
            levels: MOST_LEVELS,
            values: size.max(MANY_VALUES),
            data: size.saturating_mul(2).saturating_add(MUCH_DATA),
        }
    }

    fn take(&mut self, event: &Event) -> Result<(), &'static str> {
        let (size, levels) = match event {
            Event::StartArray(_) | Event::StartDictionary(_) => (0, self.levels.checked_sub(1)),
            Event::EndCollection => {
                self.levels += 1;
                return Ok(());
            }
            Event::String(text) => (text.len(), Some(self.levels)),
            Event::Data(data) => (data.len(), Some(self.levels)),
            _ => (0, Some(self.levels)),
        };
        self.levels = levels.ok_or(TOO_DEEP)?;
        self.values = self.values.checked_sub(1).ok_or(TOO_LARGE)?;
        self.data = self.data.checked_sub(size).ok_or(TOO_LARGE)?;
        Ok(())
    }
}

pub fn read(plist: &[u8]) -> Result<Value, &'static str> {
    let mut room = Room::of(plist.len());
    let mut refused = None;
    let events = Reader::new(Cursor::new(plist)).map_while(|event| {
        let taken = event.as_ref().map_or(Ok(()), |event| room.take(event));
        refused = taken.err();
        refused.is_none().then_some(event)
    });
    let read = Value::from_events(events);
    match refused {
        Some(why) => Err(why),
        None => read.map_err(|_| NOT_READABLE),
    }
}
