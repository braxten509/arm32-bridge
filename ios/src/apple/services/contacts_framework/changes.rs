//! What a game changed in a contact, as changes to single rows of the phone's address book.
//!
//! Used by `super::saving`. Uses `super::fetched` (what the phone said when the game got the contact) and
//! the rows `super::saving` makes of a contact.
//!
//! A contact of the phone can be several accounts' cards shown as one. So each value goes back to the row
//! it came from, on its own card, and nothing the game left alone is touched.
//!
//! Main parts, in order: `update`, values there is one of, lists, the birthday and the picture.

use super::fetched::{self, MASK, ROW};
use super::phone::{self, Person};
use super::saving::{self, date_text, line, read, Failure};
use super::text_of;
use crate::apple::core_data::plist::xml_format::base64_encode;
use crate::apple::core_data::{collections, data};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};

/// `CNErrorCodeRecordDoesNotExist`.
const NO_RECORD: isize = 200;
/// Values a contact has one of, though several cards may each hold a row of them.
const SINGLE: [&str; 4] = ["name", "nickname", "organization", "note"];
/// The lists of labeled values: Android's kind and the contact's key.
const LISTS: [(&str, &str); 7] = [
    ("phone_v2", "phoneNumbers"),
    ("email_v2", "emailAddresses"),
    ("website", "urlAddresses"),
    ("relation", "contactRelations"),
    ("postal-address_v2", "postalAddresses"),
    ("im", "instantMessageAddresses"),
    ("contact_event", "dates"),
];
const EVENT: &str = "contact_event";
/// Android's kind of event that is the birthday.
const BIRTHDAY: &str = "3";
/// In an address's row: the whole address as text, and where its parts start.
const WHOLE: usize = 0;
const FIRST_PART: usize = 3;
/// In a message service's row: the number of the service and its name.
const SERVICE_NUMBER: usize = 4;
const SERVICE_NAME: usize = 5;
/// In a labeled row: its kind of label and the text of a label of one's own.
const LABEL: std::ops::Range<usize> = 1..3;

/// One labeled value: the number of the row it came from, and the row's columns.
#[derive(Clone)]
struct Entry {
    id: Option<String>,
    columns: Vec<String>,
}

/// The lines that carry out what the game changed in `contact`.
pub(super) fn update(contact: Id, lines: &mut Vec<String>) -> Result<(), Failure> {
    let identifier = text_of(contact, "identifier");
    let everyone = phone::everyone();
    let Some(current) = everyone.iter().find(|person| person.key == identifier) else {
        return Err((NO_RECORD, "The contact does not exist."));
    };
    // What the game saw when it got the contact: only what differs from that was changed by it.
    let seen = fetched::snapshot_of(contact).filter(|seen| seen.key == identifier);
    let seen: &Person = seen.as_deref().unwrap_or(current);
    let before = fetched::contact(seen, "CNContact", u64::MAX);
    let now = fetched::contact(current, "CNContact", u64::MAX);
    let mask = property_get(contact, MASK).unwrap_or(u64::MAX);
    // A key the game never fetched reads as it was, so it changes nothing.
    let value = |key: &str| {
        let from = if fetched::has_bit(mask, key) { contact } else { before };
        read(from, key)
    };
    lines.push(line(&["update", &identifier]));
    for kind in SINGLE {
        single(kind, current, &value, before, lines);
    }
    for (kind, key) in LISTS {
        let new = entries(kind, key, &value);
        let old = entries(kind, key, &|key| read(before, key));
        let there = entries(kind, key, &|key| read(now, key));
        list(kind, current, old, new, &there, lines);
    }
    birthday(current, &value, before, lines);
    picture(current, &value, before, lines);
    counted::release(before);
    counted::release(now);
    Ok(())
}

/// The card new values of a kind go on: that of the first row of the kind, else the name's.
fn card<'person>(person: &'person Person, kind: &str) -> &'person str {
    let of = |wanted: &str| {
        person
            .rows
            .iter()
            .find(|row| row.kind == wanted && !row.card.is_empty())
    };
    of(kind)
        .or_else(|| of("name"))
        .or_else(|| person.rows.iter().find(|row| !row.card.is_empty()))
        .map_or("", |row| row.card.as_str())
}

/// A line that sets some columns of one row; an empty value empties the column.
fn change(id: &str, kind: &str, columns: &[(usize, String)]) -> String {
    let places: Vec<String> = columns.iter().map(|(place, _)| place.to_string()).collect();
    let mut words = vec!["change", id, kind];
    for (place, (_, value)) in places.iter().zip(columns) {
        words.extend([place.as_str(), value.as_str()]);
    }
    line(&words)
}

fn put(person: &Person, kind: &str, columns: &[String]) -> String {
    let mut words = vec!["put", card(person, kind), kind];
    words.extend(columns.iter().map(String::as_str));
    line(&words)
}

// ----- Values there is one of -----

fn single(kind: &str, current: &Person, value: &dyn Fn(&str) -> Id, before: Id, lines: &mut Vec<String>) {
    let row_of = |rows: Vec<Vec<String>>| rows.into_iter().next().unwrap_or_default();
    let new = row_of(saving::rows(kind, value));
    let old = row_of(saving::rows(kind, &|key| read(before, key)));
    let width = new.len().max(old.len());
    let word = |row: &[String], place: usize| row.get(place).cloned().unwrap_or_default();
    // Each column goes back to the row it was read from: the first that has something in it.
    let mut targets: Vec<(&str, Vec<(usize, String)>)> = Vec::new();
    let mut added = vec![String::new(); width];
    let mut adds = false;
    for (place, slot) in added.iter_mut().enumerate() {
        let text = word(&new, place);
        if text == word(&old, place) {
            continue;
        }
        let of_kind = || current.rows_of(kind).filter(|row| !row.id.is_empty());
        let target = of_kind()
            .find(|row| !row.data[place].is_empty())
            .or_else(|| of_kind().next());
        match target {
            Some(row) => match targets.iter_mut().find(|(id, _)| *id == row.id) {
                Some((_, columns)) => columns.push((place, text)),
                None => targets.push((&row.id, vec![(place, text)])),
            },
            None => {
                adds |= !text.is_empty();
                *slot = text;
            }
        }
    }
    for (id, mut columns) in targets {
        // The name as one text is made anew by Android from its parts.
        if kind == "name" {
            columns.push((WHOLE, String::new()));
        }
        lines.push(change(id, kind, &columns));
    }
    if adds {
        lines.push(put(current, kind, &added));
    }
}

// ----- Lists -----

/// The labeled values of a list, each with the row it came from, in the list's order.
fn entries(kind: &str, key: &str, value: &dyn Fn(&str) -> Id) -> Vec<Entry> {
    let holder = value(key);
    if holder == 0 {
        return Vec::new();
    }
    // A date that names no day makes no row.
    let identifiers: Vec<Option<String>> = collections::array_items(holder)
        .into_iter()
        .filter(|&entry| kind != EVENT || date_text(runtime::send(entry, "value", &[])).is_some())
        .map(|entry| text_of(entry, "identifier").strip_prefix(ROW).map(str::to_string))
        .collect();
    // The birthday is an event too, but not of this list.
    let rows = saving::rows(kind, &|wanted| {
        if wanted == "birthday" {
            0
        } else {
            value(wanted)
        }
    });
    rows.into_iter()
        .zip(identifiers)
        .map(|(columns, id)| Entry { id, columns })
        .collect()
}

fn same(left: &[String], right: &[String]) -> bool {
    let width = left.len().max(right.len());
    let word = |row: &[String], place: usize| row.get(place).cloned().unwrap_or_default();
    (0..width).all(|place| word(left, place) == word(right, place))
}

/// Pairs what was with what is wanted: by row, then by being alike, then by label.
fn pairs(old: &[Entry], new: &[Entry]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut partner: Vec<Option<usize>> = vec![None; new.len()];
    let mut taken = vec![false; old.len()];
    let mut claim = |wanted: usize, partner: &mut Vec<Option<usize>>, fits: &dyn Fn(&Entry) -> bool| {
        if partner[wanted].is_some() {
            return;
        }
        let place = old
            .iter()
            .enumerate()
            .position(|(place, entry)| !taken[place] && fits(entry));
        if let Some(place) = place {
            taken[place] = true;
            partner[wanted] = Some(place);
        }
    };
    for (wanted, entry) in new.iter().enumerate() {
        if entry.id.is_some() {
            claim(wanted, &mut partner, &|old| old.id == entry.id);
        }
    }
    for (wanted, entry) in new.iter().enumerate() {
        claim(wanted, &mut partner, &|old| same(&old.columns, &entry.columns));
    }
    // A value rebuilt by the game (the older address book's way) replaces one with the same label.
    for (wanted, entry) in new.iter().enumerate() {
        let label = entry.columns.get(LABEL);
        claim(wanted, &mut partner, &|old| old.columns.get(LABEL) == label);
    }
    let removed = (0..old.len()).filter(|&place| !taken[place]);
    partner
        .iter()
        .enumerate()
        .map(|(wanted, &place)| (place, Some(wanted)))
        .chain(removed.map(|place| (Some(place), None)))
        .collect()
}

fn list(kind: &str, current: &Person, old: Vec<Entry>, new: Vec<Entry>, there: &[Entry], lines: &mut Vec<String>) {
    // The row on the phone now that this value was, by its number or else by being alike.
    let row_of = |entry: &Entry| -> Option<String> {
        there
            .iter()
            .find(|now| entry.id.is_some() && now.id == entry.id)
            .or_else(|| {
                there
                    .iter()
                    .find(|now| entry.id.is_none() && same(&now.columns, &entry.columns))
            })
            .and_then(|now| now.id.clone())
    };
    for (before, after) in pairs(&old, &new) {
        match (before.map(|place| &old[place]), after.map(|place| &new[place])) {
            (Some(before), Some(after)) => {
                if same(&before.columns, &after.columns) {
                    continue;
                }
                match row_of(before) {
                    Some(id) => lines.push(change(&id, kind, &differing(kind, before, after))),
                    None => lines.push(put(current, kind, &after.columns)),
                }
            }
            (Some(before), None) => {
                if let Some(id) = row_of(before) {
                    lines.push(line(&["drop", &id]));
                }
            }
            (None, Some(after)) => lines.push(put(current, kind, &after.columns)),
            (None, None) => {}
        }
    }
}

/// The columns to write for a value that changed.
fn differing(kind: &str, before: &Entry, after: &Entry) -> Vec<(usize, String)> {
    let width = before.columns.len().max(after.columns.len());
    let word = |row: &[String], place: usize| row.get(place).cloned().unwrap_or_default();
    let changed = |place: usize| word(&before.columns, place) != word(&after.columns, place);
    let label = LABEL.into_iter().any(changed);
    // An address's parts go together, and Android makes its one text anew from them.
    let address = kind == "postal-address_v2" && (FIRST_PART..width).any(changed);
    // A message service's name goes with the number that says it is one of the game's own.
    let service = kind == "im" && changed(SERVICE_NAME);
    let mut columns: Vec<(usize, String)> = (0..width)
        .filter(|&place| {
            changed(place)
                || (label && LABEL.contains(&place))
                || (address && place >= FIRST_PART)
                || (service && place == SERVICE_NUMBER)
        })
        .map(|place| (place, word(&after.columns, place)))
        .collect();
    if address {
        columns.push((WHOLE, String::new()));
    }
    columns
}

// ----- The birthday and the picture -----

fn birthday(current: &Person, value: &dyn Fn(&str) -> Id, before: Id, lines: &mut Vec<String>) {
    let new = date_text(value("birthday"));
    if new == date_text(read(before, "birthday")) {
        return;
    }
    let row = current
        .rows_of(EVENT)
        .find(|row| row.data[1] == BIRTHDAY && !row.id.is_empty());
    match (row, new) {
        (Some(row), Some(date)) => lines.push(change(&row.id, EVENT, &[(0, date)])),
        (Some(row), None) => lines.push(line(&["drop", &row.id])),
        (None, Some(date)) => lines.push(put(current, EVENT, &[date, BIRTHDAY.to_string()])),
        (None, None) => {}
    }
}

fn picture(current: &Person, value: &dyn Fn(&str) -> Id, before: Id, lines: &mut Vec<String>) {
    let new = data::bytes(value("imageData"));
    if new == data::bytes(read(before, "imageData")) {
        return;
    }
    let (row, _) = phone::picture(&current.number);
    match (row.is_empty(), new.is_empty()) {
        (false, false) => lines.push(change(&row, "photo", &[(0, base64_encode(&new))])),
        (false, true) => lines.push(line(&["drop", &row])),
        (true, false) => lines.push(put(current, "photo", &[base64_encode(&new)])),
        (true, true) => {}
    }
}
