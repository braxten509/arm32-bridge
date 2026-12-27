//! `CNContactVCardSerialization`: contacts written as vCard 3.0 text and read back.
//!
//! Used by `super::register`. Uses `crate::apple::core_data`, `super`'s helpers, `formatting` for the
//! full name and `values` for labeled values.
//!
//! Main parts, in order: `register`, writing a card, reading cards, and the text rules of vCard.

use super::formatting::full_name;
use super::values::{labeled, set_part};
use super::{keep_text, list_of, text_of};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class};
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The text parts of a contact kept as one card line each: (property, line name).
const SIMPLE: [(&str, &str); 3] = [("nickname", "NICKNAME"), ("jobTitle", "TITLE"), ("note", "NOTE")];
/// The labeled text lists: (property, line name).
const LABELED: [(&str, &str); 3] = [
    ("phoneNumbers", "TEL"),
    ("emailAddresses", "EMAIL"),
    ("urlAddresses", "URL"),
];
/// The system's labels and the vCard `type` written for them.
const LABELS: [(&str, &str); 6] = [
    ("_$!<Home>!$_", "HOME"),
    ("_$!<Work>!$_", "WORK"),
    ("_$!<Mobile>!$_", "CELL"),
    ("_$!<Main>!$_", "MAIN"),
    ("iPhone", "IPHONE"),
    ("_$!<Other>!$_", "OTHER"),
];
/// `NSDateComponentUndefined`.
const UNDEFINED: isize = isize::MAX;

pub(super) fn register() {
    let class = define_class("CNContactVCardSerialization", "NSObject", 8);
    class_methods(
        class,
        &[
            ("descriptorForRequiredKeys", keys as usize),
            ("dataWithContacts:error:", write as usize),
            ("contactsWithData:error:", read as usize),
        ],
    );
}

extern "C" fn keys(_this: Class, _: Sel) -> Id {
    super::autoreleased_text("CNContactVCardKeys")
}

extern "C" fn write(_this: Class, _: Sel, contacts: Id, _error: *mut Id) -> Id {
    let cards: String = match contacts {
        0 => String::new(),
        list => collections::array_items(list).into_iter().map(card).collect(),
    };
    counted::autorelease(data::make(cards.as_bytes()))
}

fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "")
        .replace(',', "\\,")
        .replace(';', "\\;")
}

fn line(card: &mut String, name: &str, value: &str) {
    card.push_str(name);
    card.push(':');
    card.push_str(value);
    card.push_str("\r\n");
}

fn type_of(label: &str) -> String {
    if label.is_empty() {
        return String::new();
    }
    let kind = LABELS
        .iter()
        .find(|(system, _)| *system == label)
        .map_or_else(|| label.replace([';', ':', ','], " "), |(_, kind)| kind.to_string());
    format!(";type={kind}")
}

fn card(contact: Id) -> String {
    let mut card = String::from("BEGIN:VCARD\r\nVERSION:3.0\r\n");
    let parts = ["familyName", "givenName", "middleName", "namePrefix", "nameSuffix"]
        .map(|key| escaped(&text_of(contact, key)))
        .join(";");
    line(&mut card, "N", &parts);
    line(&mut card, "FN", &escaped(&full_name(contact, 0).unwrap_or_default()));
    for (key, name) in SIMPLE {
        let text = text_of(contact, key);
        if !text.is_empty() {
            line(&mut card, name, &escaped(&text));
        }
    }
    let organization = text_of(contact, "organizationName");
    let department = text_of(contact, "departmentName");
    if !organization.is_empty() || !department.is_empty() {
        let both = format!("{};{}", escaped(&organization), escaped(&department));
        line(&mut card, "ORG", &both);
    }
    for (key, name) in LABELED {
        for entry in list_of(contact, key) {
            let value = runtime::send(entry, "value", &[]);
            let value = if key == "phoneNumbers" {
                text_of(value, "stringValue")
            } else if value == 0 {
                String::new()
            } else {
                string::get(value)
            };
            let name = format!("{name}{}", type_of(&text_of(entry, "label")));
            line(&mut card, &name, &escaped(&value));
        }
    }
    for entry in list_of(contact, "postalAddresses") {
        let address = runtime::send(entry, "value", &[]);
        let parts = ["street", "city", "state", "postalCode", "country"]
            .map(|key| escaped(&text_of(address, key)))
            .join(";");
        let name = format!("ADR{}", type_of(&text_of(entry, "label")));
        line(&mut card, &name, &format!(";;{parts}"));
    }
    write_birthday(&mut card, runtime::send(contact, "birthday", &[]));
    card.push_str("END:VCARD\r\n");
    card
}

fn write_birthday(card: &mut String, date: Id) {
    if date == 0 {
        return;
    }
    let part = |name: &str| runtime::send(date, name, &[]) as isize;
    let (year, month, day) = (part("year"), part("month"), part("day"));
    if month == UNDEFINED || day == UNDEFINED {
        return;
    }
    let text = if year == UNDEFINED {
        format!("--{month:02}-{day:02}")
    } else {
        format!("{year:04}-{month:02}-{day:02}")
    };
    line(card, "BDAY", &text);
}

/// Splits a value at the separators that are not escaped, and takes the escapes away.
fn pieces(value: &str, separator: char) -> Vec<String> {
    let mut list = vec![String::new()];
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        let current = list.len() - 1;
        match letter {
            '\\' => match letters.next() {
                Some('n' | 'N') => list[current].push('\n'),
                Some(other) => list[current].push(other),
                None => {}
            },
            letter if letter == separator => list.push(String::new()),
            letter => list[current].push(letter),
        }
    }
    list
}

fn unescaped(value: &str) -> String {
    // A separator no text can hold leaves the value in one piece.
    pieces(value, '\0').concat()
}

/// The label of a card line's parameters, in the system's words where it has them.
fn label_of(parameters: &str) -> String {
    parameters
        .split(';')
        .filter_map(|parameter| {
            let (name, value) = parameter.split_once('=').unwrap_or(("type", parameter));
            name.eq_ignore_ascii_case("type").then_some(value)
        })
        .flat_map(|values| values.split(','))
        .filter(|kind| {
            !["VOICE", "PREF", "INTERNET"]
                .iter()
                .any(|skip| kind.eq_ignore_ascii_case(skip))
        })
        .map(|kind| {
            LABELS
                .iter()
                .find(|(_, short)| short.eq_ignore_ascii_case(kind))
                .map_or_else(|| kind.to_string(), |(system, _)| system.to_string())
        })
        .next()
        .unwrap_or_default()
}

/// The cards of a text, each a list of its unfolded lines.
fn cards(text: &str) -> Vec<Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        match (raw.strip_prefix([' ', '\t']), lines.last_mut()) {
            (Some(rest), Some(last)) => last.push_str(rest),
            _ => lines.push(raw.to_string()),
        }
    }
    let mut list = Vec::new();
    let mut open: Option<Vec<String>> = None;
    for line in lines {
        if line.eq_ignore_ascii_case("BEGIN:VCARD") {
            open = Some(Vec::new());
        } else if line.eq_ignore_ascii_case("END:VCARD") {
            list.extend(open.take());
        } else if let Some(card) = open.as_mut() {
            card.push(line);
        }
    }
    list
}

extern "C" fn read(_this: Class, _: Sel, card_data: Id, error: *mut Id) -> Id {
    let bytes = if card_data == 0 {
        Vec::new()
    } else {
        data::bytes(card_data)
    };
    let text = String::from_utf8_lossy(&bytes);
    let cards = cards(&text);
    if cards.is_empty() {
        super::store::give_error(error, super::store::PARSE_ERROR, "The data holds no vCard.");
        return 0;
    }
    let contacts: Vec<Id> = cards.iter().map(|card| contact(card)).collect();
    let list = collections::array_from(&contacts);
    for contact in contacts {
        counted::release(contact);
    }
    counted::autorelease(list)
}

/// A new contact from a card's lines, owned by the caller.
fn contact(card: &[String]) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("CNMutableContact"));
    let made = runtime::send(made, "init", &[]);
    let mut lists: Vec<(&str, Vec<Id>)> = Vec::new();
    let mut add = |key: &'static str, label: &str, value: Id| {
        let label = super::autoreleased_text(label);
        let entry = labeled(label, value);
        match lists.iter_mut().find(|(known, _)| *known == key) {
            Some((_, list)) => list.push(entry),
            None => lists.push((key, vec![entry])),
        }
    };
    for line in card {
        let Some((head, value)) = line.split_once(':') else {
            continue;
        };
        let (name, parameters) = head.split_once(';').unwrap_or((head, ""));
        // A line may carry a group before its name, as in `item1.TEL`.
        let name = name.rsplit('.').next().unwrap_or(name).to_ascii_uppercase();
        if let Some((key, _)) = SIMPLE.iter().find(|(_, known)| *known == name) {
            keep_text(made, key, &unescaped(value));
        } else if let Some((key, _)) = LABELED.iter().find(|(_, known)| *known == name) {
            let text = super::autoreleased_text(&unescaped(value));
            let value = if *key == "phoneNumbers" {
                let class = runtime::class_named("CNPhoneNumber");
                runtime::send(class, "phoneNumberWithStringValue:", &[text])
            } else {
                text
            };
            add(key, &label_of(parameters), value);
        } else if name == "N" {
            let keys = ["familyName", "givenName", "middleName", "namePrefix", "nameSuffix"];
            for (key, part) in keys.iter().zip(pieces(value, ';')) {
                keep_text(made, key, &part);
            }
        } else if name == "ORG" {
            for (key, part) in ["organizationName", "departmentName"].iter().zip(pieces(value, ';')) {
                keep_text(made, key, &part);
            }
        } else if name == "ADR" {
            let address = runtime::alloc_instance(runtime::class_named("CNMutablePostalAddress"));
            let keys = ["street", "city", "state", "postalCode", "country"];
            for (key, part) in keys.iter().zip(pieces(value, ';').into_iter().skip(2)) {
                set_part(address, key, &part);
            }
            add("postalAddresses", &label_of(parameters), address);
            counted::release(address);
        } else if name == "BDAY" {
            read_birthday(made, value);
        }
    }
    for (key, entries) in lists {
        let list = collections::array_from(&entries);
        property_set_object(made, key, list);
        counted::release(list);
        for entry in entries {
            counted::release(entry);
        }
    }
    made
}

/// `1990-04-23`, `19900423` or, without a year, `--04-23`.
fn read_birthday(contact: Id, value: &str) {
    let digits: String = value
        .chars()
        .take_while(|&letter| letter != 'T')
        .filter(char::is_ascii_digit)
        .collect();
    let (year, rest) = match digits.len() {
        8 => (digits[..4].parse::<usize>().ok(), &digits[4..]),
        4 => (None, digits.as_str()),
        _ => return,
    };
    let (Ok(month), Ok(day)) = (rest[..2].parse::<usize>(), rest[2..].parse::<usize>()) else {
        return;
    };
    let date = runtime::alloc_instance(runtime::class_named("NSDateComponents"));
    let date = runtime::send(date, "init", &[]);
    if let Some(year) = year {
        runtime::send(date, "setYear:", &[year]);
    }
    runtime::send(date, "setMonth:", &[month]);
    runtime::send(date, "setDay:", &[day]);
    property_set_object(contact, "birthday", date);
    counted::release(date);
}
