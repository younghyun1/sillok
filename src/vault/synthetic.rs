//! A bounded, disposable example for GUI evaluation. Only empty development vaults can be populated.
use super::profile::Vault;
use crate::error::SillokError as Error;
use jiff::{
    SignedDuration, Timestamp,
    civil::{Date, Time},
    tz::TimeZone,
};
use sillok_core::{
    action::Outcome,
    client::{Mutation, Query},
    policy::Assignment,
    schedule::rule::{Cadence, Pattern, Rule},
    task::{Category, Change, Item, Label, Plan},
};
use uuid::Uuid;

/// A synthetic event uses the same validation and projection as a user edit.
fn operation(change: Change) -> Mutation {
    Mutation {
        id: Uuid::now_v7(),
        change,
    }
}

/// Load a small split between professional work and daily rituals for the current civil day.
pub fn populate(vault: &mut Vault, zone: &str, now: Timestamp) -> Result<(), Error> {
    let used:bool=match vault.conn.query_row("SELECT EXISTS(SELECT 1 FROM ledger) OR EXISTS(SELECT 1 FROM connection) OR EXISTS(SELECT 1 FROM event)",[],|row|row.get(0)){
        Ok(value)=>value,
        Err(error)=>return Err(error.into()),
    };
    if used {
        return Err(sillok_core::Error::Denied.into());
    }
    let tz = match TimeZone::get(zone) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let today = tz.to_datetime(now).date();
    let start = match now.checked_sub(SignedDuration::from_hours(24 * 43)) {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let from = tz.to_datetime(start).date();
    let personal = vault.personal();
    let work = vault.work();
    let health = match category(vault, personal, "Wellbeing", 0x268374, start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let home = match category(vault, personal, "Home", 0xc28134, start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    let studio = match category(vault, work, "Studio", 0x476fae, start) {
        Ok(value) => value,
        Err(error) => return Err(error),
    };
    for (group, archive, title, raw_time, color) in [
        (
            health,
            personal,
            "Drink a glass of water",
            "08:00",
            0x2587ad,
        ),
        (
            studio,
            work,
            "Review the studio calendar",
            "09:30",
            0x546eab,
        ),
        (health, personal, "Take a walk outside", "12:30", 0x268374),
        (home, personal, "Water the herbs", "17:00", 0xba792e),
        (
            health,
            personal,
            "Read for twenty minutes",
            "21:00",
            0x8554aa,
        ),
    ] {
        let time = match raw_time.parse::<Time>() {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        let mut item = task(title, group, None);
        item.accent = Some(color);
        let id = item.id;
        let cadence = Cadence::Calendar {
            every: 1,
            pattern: Pattern::Daily,
            times: vec![time],
        };
        let plan = Plan {
            rule: Rule::new(from.to_datetime(time), zone.to_owned(), cadence),
            assignment: Assignment::Anyone,
            measure: None,
            follow_device: None,
            from: start,
        };
        match vault.commit(
            archive,
            vec![
                operation(Change::Save {
                    base: None,
                    item: Box::new(item),
                }),
                operation(Change::Schedule {
                    base: None,
                    item: id,
                    plan: Some(Box::new(plan)),
                }),
            ],
            start,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    match history(vault, today, zone, now) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    let tomorrow = match today.tomorrow() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    let yesterday = match today.yesterday() {
        Ok(value) => value,
        Err(error) => return Err(error.into()),
    };
    for (archive, title, group, due) in [
        (
            work,
            "Choose paper for the field guide",
            studio,
            Some(today),
        ),
        (personal, "Pick up the frames", home, Some(today)),
        (
            work,
            "Share the new cover sketches",
            studio,
            Some(yesterday),
        ),
        (personal, "Plan a trail for Saturday", health, None),
        (personal, "Return the library books", home, Some(tomorrow)),
        (work, "Book a proofing session", studio, Some(tomorrow)),
    ] {
        let item = Box::new(task(title, group, due));
        match vault.commit(
            archive,
            vec![operation(Change::Save { base: None, item })],
            now,
        ) {
            Ok(_) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Build six weeks of genuine check-ins, skips and missed opportunities in the chosen time zone.
fn history(vault: &mut Vault, today: Date, zone: &str, now: Timestamp) -> Result<(), Error> {
    let mut query = Query::today(today, zone.to_owned());
    for day in (1..=42).rev() {
        let date = match today.checked_sub(SignedDuration::from_hours(i64::from(day) * 24)) {
            Ok(value) => value,
            Err(error) => return Err(error.into()),
        };
        query.date = date;
        let page = match vault.page(&query, now) {
            Ok(value) => value,
            Err(error) => return Err(error),
        };
        for (index, card) in page.items.into_iter().enumerate() {
            let Some(at) = card.next else {
                continue;
            };
            let pattern = (day as usize * day as usize + index * 7 + index * day as usize) % 19;
            let outcome = match pattern {
                0 | 3 | 10 | 15 => continue,
                5 => Outcome::Skip,
                _ => Outcome::Done {
                    amount: card.amount,
                },
            };
            let actual = match at
                .slot
                .when
                .checked_add(SignedDuration::from_mins(pattern as i64 - 9))
            {
                Ok(value) => value,
                Err(error) => return Err(error.into()),
            };
            match vault.act(Uuid::now_v7(), at, outcome, None, actual) {
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
    }
    Ok(())
}

/// Construct a decorated category without external assets.
fn category(
    vault: &mut Vault,
    archive: Uuid,
    name: &str,
    color: u32,
    now: Timestamp,
) -> Result<Uuid, Error> {
    let id = Uuid::now_v7();
    let name = match Label::try_new(name) {
        Ok(value) => value,
        Err(_) => return Err(sillok_core::Error::Reference.into()),
    };
    let category = Category {
        id,
        name,
        parent: None,
        accent: Some(color),
        icon: String::new(),
        position: 0,
    };
    match vault.commit(
        archive,
        vec![operation(Change::Group {
            base: None,
            category,
        })],
        now,
    ) {
        Ok(_) => {}
        Err(error) => return Err(error),
    }
    Ok(id)
}

/// No synthetic task has a live alarm or an external delivery destination.
fn task(title: &str, category: Uuid, due: Option<Date>) -> Item {
    Item {
        id: Uuid::now_v7(),
        title: title.to_owned(),
        categories: vec![category],
        due,
        ..Item::default()
    }
}
