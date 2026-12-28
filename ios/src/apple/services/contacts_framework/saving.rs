//! A `CNSaveRequest` carried out on the phone's contacts, after its own question.
//!
//! Used by `super::store`. Uses `super::phone`, `super::fetched`, `super::changes` and
//! `services::phone_services`. Only what the game changed is written. Android keeps no subgroups.
//!
//! Main parts, in order: the store's answer, the question, the contacts as rows, and Android's kinds.

use super::changes;
use super::fetched::{self, MASK, RELATIONS};
use super::phone::{self, COLUMN, RECORD};
use super::store::give_error;
use super::text_of;
use crate::apple::core_data::plist::xml_format::base64_encode;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::core_location::info_text;
use crate::apple::services::phone_services::permission;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// `CNErrorCode`s.
const COMMUNICATION: isize = 1;
const NOT_ALLOWED: isize = 100;
const POLICY: isize = 500;
/// The kinds of data row a contact is kept in.
pub(super) const KINDS: [&str; 12] = [
    "name",
    "nickname",
    "organization",
    "note",
    "phone_v2",
    "email_v2",
    "postal-address_v2",
    "website",
    "relation",
    "im",
    "contact_event",
    "photo",
];

/// `executeSaveRequest:error:` with a phone.
pub(super) fn execute(request: Id, error: *mut Id) -> bool {
    if phone::status() != phone::AUTHORIZED || !may_write() {
        give_error(error, NOT_ALLOWED, "The player has not allowed changing contacts.");
        return false;
    }
    let kept = property_get(request, "operations").unwrap_or(0) as Id;
    let operations = if kept == 0 {
        Vec::new()
    } else {
        collections::array_items(kept)
    };
    let operations: Vec<(String, Id, Id)> = operations
        .chunks_exact(3)
        .map(|three| (string::get(three[0]), three[1], three[2]))
        .collect();
    match write(&operations) {
        Ok(()) => true,
        Err((code, why)) => {
            give_error(error, code, why);
            false
        }
    }
}

/// Whether contacts may be changed, asking the player the first time. The main thread cannot wait for
/// the answer, so there the first save fails and a later one works.
pub(super) fn may_write() -> bool {
    match permission::state(phone::SAVING) {
        permission::State::Allowed => true,
        permission::State::NotAsked => {
            let question = permission::Question {
                title: format!("Allow “{}” to change your contacts?", permission::game_name()),
                message: info_text("NSContactsUsageDescription"),
            };
            let (tell, told) = std::sync::mpsc::channel();
            permission::request_explained(phone::SAVING, question, move |granted| {
                let _ = tell.send(granted);
            });
            let main = runtime::send(runtime::class_named("NSThread"), "isMainThread", &[]) & 0xFF != 0;
            !main && told.recv().unwrap_or(false)
        }
        _ => false,
    }
}

pub(super) type Failure = (isize, &'static str);
const NOT_SAVED: Failure = (COMMUNICATION, "The phone could not save the contacts.");

pub(super) fn line(columns: &[&str]) -> String {
    let clean: Vec<String> = columns
        .iter()
        .map(|column| column.replace([COLUMN, RECORD], " "))
        .collect();
    clean.join(&COLUMN.to_string())
}

fn send(lines: &[String]) -> Result<Vec<String>, Failure> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    phone::save(&lines.join(&RECORD.to_string())).ok_or(NOT_SAVED)
}

/// Writes contacts and groups first, then who belongs to which group, which needs their identifiers.
pub(super) fn write(operations: &[(String, Id, Id)]) -> Result<(), Failure> {
    let mut lines = Vec::new();
    let mut new_contacts = Vec::new();
    let mut new_groups = Vec::new();
    let groups_before = phone::groups();
    for (operation, record, _) in operations {
        let record = *record;
        match operation.split(':').next().unwrap_or("") {
            "addContact" => {
                lines.push(line(&["add"]));
                let mask = property_get(record, MASK).unwrap_or(u64::MAX);
                for kind in KINDS {
                    for row in rows(kind, &|key| {
                        if fetched::has_bit(mask, key) {
                            read(record, key)
                        } else {
                            0
                        }
                    }) {
                        lines.push(row_line(kind, &row));
                    }
                }
                new_contacts.push(record);
            }
            "updateContact" => changes::update(record, &mut lines)?,
            "deleteContact" => lines.push(line(&["delete", &text_of(record, "identifier")])),
            "addGroup" => {
                lines.push(line(&["addgroup", &text_of(record, "name")]));
                new_groups.push(record);
            }
            "updateGroup" => lines.push(line(&[
                "updategroup",
                &text_of(record, "identifier"),
                &text_of(record, "name"),
            ])),
            "deleteGroup" => lines.push(line(&["deletegroup", &text_of(record, "identifier")])),
            "addSubgroup" | "removeSubgroup" => return Err((POLICY, "This phone keeps no subgroups.")),
            _ => {}
        }
    }
    let keys = send(&lines)?;
    for (contact, key) in new_contacts.iter().zip(&keys) {
        name(*contact, key);
    }
    if !new_groups.is_empty() {
        let mut fresh: Vec<(String, String)> = phone::groups()
            .into_iter()
            .filter(|group| !groups_before.contains(group))
            .collect();
        for group in new_groups {
            let wanted = text_of(group, "name");
            if let Some(place) = fresh.iter().position(|(_, name)| *name == wanted) {
                name(group, &fresh.remove(place).0);
            }
        }
    }
    let members: Vec<String> = operations
        .iter()
        .filter_map(|(operation, contact, group)| {
            let word = match operation.split(':').next() {
                Some("addMember") => "member",
                Some("removeMember") => "unmember",
                _ => return None,
            };
            let (contact, group) = (text_of(*contact, "identifier"), text_of(*group, "identifier"));
            Some(line(&[word, &contact, &group]))
        })
        .collect();
    send(&members).map(|_| ())
}

fn name(record: Id, identifier: &str) {
    if identifier.is_empty() {
        return;
    }
    let text = string::make(identifier);
    property_set_object(record, "identifier", text);
    counted::release(text);
}

fn row_line(kind: &str, row: &[String]) -> String {
    let mut columns = vec!["row", kind];
    columns.extend(row.iter().map(String::as_str));
    line(&columns)
}

/// The object a getter answers; nil of nil.
pub(super) fn read(object: Id, key: &str) -> Id {
    if object == 0 {
        return 0;
    }
    runtime::send(object, key, &[])
}

fn text(object: Id) -> String {
    if object == 0 {
        String::new()
    } else {
        string::get(object)
    }
}

/// A contact's rows of one kind, each the values of Android's `data1` and on.
pub(super) fn rows(kind: &str, value: &dyn Fn(&str) -> Id) -> Vec<Vec<String>> {
    let word = |key: &str| text(value(key));
    let single = |row: Vec<String>| {
        if row.iter().all(String::is_empty) {
            Vec::new()
        } else {
            vec![row]
        }
    };
    let labeled = |key: &str| -> Vec<(String, Id)> {
        let list = value(key);
        if list == 0 {
            return Vec::new();
        }
        collections::array_items(list)
            .into_iter()
            .map(|entry| (text_of(entry, "label"), runtime::send(entry, "value", &[])))
            .collect()
    };
    // A value with its label: `data1`, the kind's number, and the label of one of the game's own.
    let tagged = |first: String, label: &str| {
        let (number, own) = android_kind(kind, label);
        vec![first, number, own]
    };
    match kind {
        "name" => single(vec![
            String::new(),
            word("givenName"),
            word("familyName"),
            word("namePrefix"),
            word("middleName"),
            word("nameSuffix"),
            word("phoneticGivenName"),
            word("phoneticMiddleName"),
            word("phoneticFamilyName"),
        ]),
        "nickname" => single(vec![word("nickname")]),
        "note" => single(vec![word("note")]),
        "organization" => single(vec![
            word("organizationName"),
            String::new(),
            String::new(),
            word("jobTitle"),
            word("departmentName"),
            String::new(),
            String::new(),
            word("phoneticOrganizationName"),
        ]),
        "phone_v2" => labeled("phoneNumbers")
            .iter()
            .map(|(label, number)| tagged(text_of(*number, "stringValue"), label))
            .collect(),
        "email_v2" => labeled("emailAddresses")
            .iter()
            .map(|(label, address)| tagged(text(*address), label))
            .collect(),
        "website" => labeled("urlAddresses")
            .iter()
            .map(|(label, address)| tagged(text(*address), label))
            .collect(),
        "relation" => labeled("contactRelations")
            .iter()
            .map(|(label, relation)| tagged(text_of(*relation, "name"), label))
            .collect(),
        "postal-address_v2" => labeled("postalAddresses")
            .iter()
            .map(|(label, address)| {
                let mut row = tagged(String::new(), label);
                row.extend([
                    text_of(*address, "street"),
                    String::new(),
                    text_of(*address, "subLocality"),
                    text_of(*address, "city"),
                    text_of(*address, "state"),
                    text_of(*address, "postalCode"),
                    text_of(*address, "country"),
                ]);
                row
            })
            .collect(),
        "im" => labeled("instantMessageAddresses")
            .iter()
            .map(|(label, address)| {
                let mut row = tagged(text_of(*address, "username"), label);
                // -1: a service of the game's own naming.
                row.extend([String::new(), "-1".to_string(), text_of(*address, "service")]);
                row
            })
            .collect(),
        "contact_event" => {
            let birthday = date_text(value("birthday")).map(|date| vec![date, "3".to_string()]);
            let dates = labeled("dates")
                .into_iter()
                .filter_map(|(label, date)| Some(tagged(date_text(date)?, &label)));
            birthday.into_iter().chain(dates).collect()
        }
        "photo" => match data::bytes(value("imageData")) {
            bytes if bytes.is_empty() => Vec::new(),
            bytes => vec![vec![base64_encode(&bytes)]],
        },
        _ => Vec::new(),
    }
}

/// `yyyy-mm-dd`, or `--mm-dd`, of `NSDateComponents`.
pub(super) fn date_text(components: Id) -> Option<String> {
    if components == 0 {
        return None;
    }
    let part = |name: &str| Some(runtime::send(components, name, &[]) as isize).filter(|&number| number != isize::MAX);
    let (month, day) = (part("month")?, part("day")?);
    Some(match part("year") {
        Some(year) => format!("{year:04}-{month:02}-{day:02}"),
        None => format!("--{month:02}-{day:02}"),
    })
}

/// Android's number of a kind of value for an Apple label, and the label's text for one of its own.
pub(super) fn android_kind(kind: &str, label: &str) -> (String, String) {
    let number = match (kind, label) {
        ("phone_v2", "_$!<Home>!$_") => 1,
        ("phone_v2", "_$!<Mobile>!$_" | "iPhone") => 2,
        ("phone_v2", "_$!<Work>!$_") => 3,
        ("phone_v2", "_$!<WorkFAX>!$_") => 4,
        ("phone_v2", "_$!<HomeFAX>!$_") => 5,
        ("phone_v2", "_$!<Pager>!$_") => 6,
        ("phone_v2", "_$!<Other>!$_") => 7,
        ("phone_v2", "_$!<Main>!$_") => 12,
        ("email_v2" | "im" | "postal-address_v2", "_$!<Home>!$_") => 1,
        ("email_v2" | "im" | "postal-address_v2", "_$!<Work>!$_") => 2,
        ("email_v2" | "im" | "postal-address_v2", "_$!<Other>!$_") => 3,
        ("email_v2", "_$!<Mobile>!$_") => 4,
        ("website", "_$!<HomePage>!$_") => 1,
        ("website", "_$!<Home>!$_") => 4,
        ("website", "_$!<Work>!$_") => 5,
        ("website", "_$!<Other>!$_") => 7,
        ("contact_event", "_$!<Anniversary>!$_") => 1,
        ("contact_event", "_$!<Other>!$_") => 2,
        ("relation", label) if label != "_$!<Other>!$_" => RELATIONS
            .iter()
            .position(|&known| known == label)
            .map_or(0, |place| place + 1),
        _ => 0,
    };
    let own = if number == 0 { label.to_string() } else { String::new() };
    (number.to_string(), own)
}
