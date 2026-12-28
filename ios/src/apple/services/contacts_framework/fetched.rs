//! `CNContact`s made from the phone's rows, holding only the keys a fetch asked for.
//!
//! Used by `super::store` and `super::picker`. Uses `super::phone`, `super::values` and `shared::properties`.
//! Asking a fetched contact for a key left out raises, as on an iPhone.
//!
//! Main parts, in order: the keys, `register`, reading a key, making a contact, and its values.

use std::sync::{Arc, Mutex, MutexGuard};

use super::phone::{Person, Row};
use super::values::labeled;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The keys a fetch can name, in the order of the bits that say which are there.
pub(super) const KEYS: [&str; 30] = [
    "identifier",
    "contactType",
    "namePrefix",
    "givenName",
    "middleName",
    "familyName",
    "previousFamilyName",
    "nameSuffix",
    "nickname",
    "organizationName",
    "departmentName",
    "jobTitle",
    "phoneticGivenName",
    "phoneticMiddleName",
    "phoneticFamilyName",
    "phoneticOrganizationName",
    "birthday",
    "nonGregorianBirthday",
    "note",
    "imageData",
    "thumbnailImageData",
    "imageDataAvailable",
    "phoneNumbers",
    "emailAddresses",
    "postalAddresses",
    "dates",
    "urlAddresses",
    "contactRelations",
    "socialProfiles",
    "instantMessageAddresses",
];
pub(super) const FETCHED: &str = "GameBridgeFetchedContact";
pub(super) const FETCHED_MUTABLE: &str = "GameBridgeFetchedMutableContact";
/// Which keys of a fetched contact are there.
pub(super) const MASK: &str = "fetchedKeys";
/// What the phone said of a contact when the game got it: the number of the kept copy, from 1.
pub(super) const SNAPSHOT: &str = "fetchedSnapshot";
/// Starts the identifier of a labeled value that came from a row of the phone, before the row's number.
pub(super) const ROW: &str = "android-row-";
/// The contact-data rows of Android, by kind.
const NAME: &str = "name";

/// Apple's class for the descriptors that stand for many keys.
const DESCRIPTOR: &str = "CNAggregateKeyDescriptor";

/// Makes the classes of fetched contacts and of the key descriptors.
pub(super) fn register() {
    let descriptor = define_class(DESCRIPTOR, "NSObject", 8);
    methods(
        descriptor,
        &[
            ("description", descriptor_description as usize),
            ("copyWithZone:", itself as usize),
        ],
    );
    let list: Vec<(&str, usize)> = KEYS
        .iter()
        .filter(|&&key| key != "identifier" && key != "imageDataAvailable")
        .map(|&key| (key, read as usize))
        .collect();
    for (class, parent) in [(FETCHED, "CNContact"), (FETCHED_MUTABLE, "CNMutableContact")] {
        let class = define_class(class, parent, 8);
        methods(class, &list);
        methods(
            class,
            &[
                ("isKeyAvailable:", available as usize),
                ("areKeysAvailable:", all_available as usize),
            ],
        );
    }
}

fn bit(key: &str) -> u64 {
    KEYS.iter()
        .position(|&known| known == key)
        .map_or(0, |place| 1 << place)
}

/// What `descriptorForRequiredKeys…` answers: a part of the framework, and the style it was asked for.
pub(super) fn descriptor(kind: &str, style: usize) -> Id {
    let made = runtime::alloc_instance(runtime::class_named(DESCRIPTOR));
    property_set_new(made, "kind", string::make(kind));
    property_set(made, "style", style as u64);
    counted::autorelease(made)
}

extern "C" fn descriptor_description(this: Id, _: Sel) -> Id {
    let kind = string::get(property_get(this, "kind").unwrap_or(0) as Id);
    let style = property_get(this, "style").unwrap_or(0);
    string::hand_out(&format!("<{DESCRIPTOR}: {this:#x}: kind={kind} style: {style}>"))
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// The keys of a list of descriptors: names, lists of names, and Apple's other descriptors.
pub(super) fn mask_of(descriptors: Id) -> u64 {
    let mut mask = bit("identifier");
    for descriptor in collections::array_items(descriptors) {
        if string::is_string(descriptor) {
            mask |= bit(&string::get(descriptor));
        } else if collections::is_array(descriptor) {
            mask |= mask_of(descriptor);
        } else {
            // An aggregate descriptor stands for every key that may be shown.
            mask = u64::MAX;
        }
    }
    mask
}

/// Whether a set of fetched keys holds this one.
pub(super) fn has_bit(mask: u64, key: &str) -> bool {
    mask & bit(key) != 0
}

/// Whether a key's value may be read.
fn has(contact: Id, key: &str) -> bool {
    has_bit(property_get(contact, MASK).unwrap_or(u64::MAX), key)
}

/// Every getter of a fetched contact: its value, or Apple's exception.
extern "C" fn read(this: Id, selector: Sel) -> u64 {
    let name = runtime::lock().sel_name(selector);
    let Some(&key) = KEYS.iter().find(|&&key| key == name) else {
        return 0;
    };
    if !has(this, key) {
        collections::raise_named(
            "CNPropertyNotFetchedException",
            "A property was not requested when contact was fetched.".to_string(),
        );
        return 0;
    }
    property_get(this, key).unwrap_or(0)
}

extern "C" fn available(this: Id, _: Sel, key: Id) -> bool {
    key != 0 && has(this, &string::get(key))
}

extern "C" fn all_available(this: Id, _: Sel, descriptors: Id) -> bool {
    let wanted = mask_of(descriptors);
    property_get(this, MASK).unwrap_or(u64::MAX) & wanted == wanted
}

// ----- Making a contact -----

fn put_text(object: Id, key: &'static str, value: &str) {
    property_set_new(object, key, string::make(value));
}

fn put_list(contact: Id, key: &'static str, list: Vec<Id>) {
    let array = collections::array_from(&list);
    list.into_iter().for_each(counted::release);
    property_set_new(contact, key, array);
}

/// Apple's labels for Android's kinds of relation, from kind 1 on.
pub(super) const RELATIONS: [&str; 14] = [
    "_$!<Assistant>!$_",
    "_$!<Brother>!$_",
    "_$!<Child>!$_",
    "_$!<Partner>!$_",
    "_$!<Father>!$_",
    "_$!<Friend>!$_",
    "_$!<Manager>!$_",
    "_$!<Mother>!$_",
    "_$!<Parent>!$_",
    "_$!<Partner>!$_",
    "_$!<Other>!$_",
    "_$!<Other>!$_",
    "_$!<Sister>!$_",
    "_$!<Spouse>!$_",
];
/// Apple's names of Android's message services, from protocol 0 on.
const MESSAGE_SERVICES: [&str; 8] = ["AIM", "MSN", "Yahoo", "Skype", "QQ", "GoogleTalk", "ICQ", "Jabber"];

/// Android's numbers for kinds of phone, address and event, as Apple's labels.
fn label(kind: &str, number: &str, own: &str) -> Id {
    let number: u32 = number.parse().unwrap_or(0);
    let apple = match (kind, number) {
        (_, 0) if !own.is_empty() => return string::make(own),
        ("relation", 1..=14) => RELATIONS[number as usize - 1],
        ("phone_v2", 1) | ("email_v2", 1) | ("postal-address_v2", 1) => "_$!<Home>!$_",
        ("phone_v2", 2) | ("email_v2", 4) => "_$!<Mobile>!$_",
        ("phone_v2", 3 | 17) | ("email_v2", 2) | ("postal-address_v2", 2) => "_$!<Work>!$_",
        ("phone_v2", 4) => "_$!<WorkFAX>!$_",
        ("phone_v2", 5) => "_$!<HomeFAX>!$_",
        ("phone_v2", 6 | 18) => "_$!<Pager>!$_",
        ("phone_v2", 12) => "_$!<Main>!$_",
        ("website", 1) => "_$!<HomePage>!$_",
        ("website", 4) => "_$!<Home>!$_",
        ("website", 5) => "_$!<Work>!$_",
        ("contact_event", 1) => "_$!<Anniversary>!$_",
        _ => "_$!<Other>!$_",
    };
    string::make(apple)
}

static SNAPSHOTS: Mutex<Vec<Arc<Person>>> = Mutex::new(Vec::new());

fn snapshots() -> MutexGuard<'static, Vec<Arc<Person>>> {
    SNAPSHOTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Remembers what a contact was made from, one copy for each different answer of the phone.
fn remember(contact: Id, person: &Person) {
    let place = {
        let mut kept = snapshots();
        match kept.iter().rposition(|known| known.as_ref() == person) {
            Some(place) => place,
            None => {
                kept.push(Arc::new(person.clone()));
                kept.len() - 1
            }
        }
    };
    property_set(contact, SNAPSHOT, place as u64 + 1);
}

/// What the phone said of this contact when the game got it.
pub(super) fn snapshot_of(contact: Id) -> Option<Arc<Person>> {
    let number = property_get(contact, SNAPSHOT)?;
    snapshots().get(usize::try_from(number).ok()?.checked_sub(1)?).cloned()
}

/// A labeled value of a row, taking over the caller's hold on `value`.
fn entry(row: &Row, value: Id) -> Id {
    let label = label(&row.kind, &row.data[1], &row.data[2]);
    let made = labeled(label, value);
    counted::release(label);
    counted::release(value);
    if !row.id.is_empty() {
        put_identifier(made, &format!("{ROW}{}", row.id));
    }
    made
}

fn put_identifier(value: Id, identifier: &str) {
    let text = string::make(identifier);
    property_set_object(value, "identifier", text);
    counted::release(text);
}

fn new_of(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "init", &[])
}

fn number_value(phone: &str) -> Id {
    let made = new_of("CNPhoneNumber");
    put_text(made, "stringValue", phone);
    made
}

fn postal(row: &Row) -> Id {
    let made = new_of("CNMutablePostalAddress");
    for (key, column) in [
        ("street", 3),
        ("subLocality", 5),
        ("city", 6),
        ("state", 7),
        ("postalCode", 8),
        ("country", 9),
    ] {
        put_text(made, key, &row.data[column]);
    }
    if row.data[3..].iter().all(String::is_empty) {
        put_text(made, "street", &row.data[0]);
    }
    made
}

/// `yyyy-mm-dd`, or `--mm-dd` without a year, as `NSDateComponents`.
fn components(date: &str) -> Id {
    let (year, rest) = match date.strip_prefix("--") {
        Some(rest) => (None, rest),
        None => match date.split_once('-') {
            Some((year, rest)) => (year.parse::<usize>().ok(), rest),
            None => return 0,
        },
    };
    let Some((month, day)) = rest.split_once('-') else {
        return 0;
    };
    let (Ok(month), Some(Ok(day))) = (month.parse::<usize>(), day.get(..2).map(str::parse::<usize>)) else {
        return 0;
    };
    let made = new_of("NSDateComponents");
    if let Some(year) = year {
        runtime::send(made, "setYear:", &[year]);
    }
    runtime::send(made, "setMonth:", &[month]);
    runtime::send(made, "setDay:", &[day]);
    made
}

/// The birthday is the event of Android's kind 3.
const BIRTHDAY_EVENT: &str = "3";

fn lists(contact: Id, person: &Person) {
    let text = |value: &str| string::make(value);
    let list = |kind: &str, make: &dyn Fn(&Row) -> Id| -> Vec<Id> {
        person
            .rows_of(kind)
            .filter(|row| !row.data[0].is_empty() || kind == "postal-address_v2")
            .map(|row| entry(row, make(row)))
            .collect()
    };
    put_list(
        contact,
        "phoneNumbers",
        list("phone_v2", &|row| number_value(&row.data[0])),
    );
    put_list(contact, "emailAddresses", list("email_v2", &|row| text(&row.data[0])));
    put_list(contact, "urlAddresses", list("website", &|row| text(&row.data[0])));
    put_list(contact, "postalAddresses", list("postal-address_v2", &postal));
    let relations = list("relation", &|row| {
        let made = new_of("CNContactRelation");
        put_text(made, "name", &row.data[0]);
        made
    });
    put_list(contact, "contactRelations", relations);
    let messages = list("im", &|row| {
        let made = new_of("CNInstantMessageAddress");
        put_text(made, "username", &row.data[0]);
        let known = row.data[4]
            .parse()
            .ok()
            .and_then(|place: usize| MESSAGE_SERVICES.get(place));
        put_text(made, "service", known.map_or(row.data[5].as_str(), |name| name));
        made
    });
    put_list(contact, "instantMessageAddresses", messages);
    put_list(contact, "socialProfiles", Vec::new());
    let dates = person
        .rows_of("contact_event")
        .filter(|row| row.data[1] != BIRTHDAY_EVENT)
        .filter_map(|row| {
            let date = components(&row.data[0]);
            (date != 0).then(|| entry(row, date))
        })
        .collect();
    put_list(contact, "dates", dates);
}

/// A new contact of `class` holding everything about this person, owned by the caller.
pub(super) fn contact(person: &Person, class: &str, mask: u64) -> Id {
    let made = new_of(class);
    remember(made, person);
    put_text(made, "identifier", &person.key);
    for (key, kind, column) in [
        ("namePrefix", NAME, 3),
        ("givenName", NAME, 1),
        ("middleName", NAME, 4),
        ("familyName", NAME, 2),
        ("nameSuffix", NAME, 5),
        ("phoneticGivenName", NAME, 6),
        ("phoneticMiddleName", NAME, 7),
        ("phoneticFamilyName", NAME, 8),
        ("nickname", "nickname", 0),
        ("organizationName", "organization", 0),
        ("jobTitle", "organization", 3),
        ("departmentName", "organization", 4),
        ("phoneticOrganizationName", "organization", 7),
        ("note", "note", 0),
    ] {
        put_text(made, key, person.first(kind, column));
    }
    put_text(made, "previousFamilyName", "");
    // A company is a contact with a company's name and no person's.
    let company = person.first(NAME, 1).is_empty()
        && person.first(NAME, 2).is_empty()
        && !person.first("organization", 0).is_empty();
    property_set(made, "contactType", u64::from(company));
    lists(made, person);
    let birthday = person
        .rows_of("contact_event")
        .find(|row| row.data[1] == BIRTHDAY_EVENT)
        .map_or(0, |row| components(&row.data[0]));
    if birthday != 0 {
        property_set_new(made, "birthday", birthday);
    }
    // Reading the picture costs, so only those who ask get it.
    let wants_picture = ["imageData", "thumbnailImageData", "imageDataAvailable"]
        .iter()
        .any(|key| mask & bit(key) != 0);
    if wants_picture && person.rows_of("photo").next().is_some() {
        let (_, encoded) = super::phone::picture(&person.number);
        if !encoded.is_empty() {
            let bytes = data::make(&crate::apple::core_data::plist::xml_format::base64_decode(&encoded));
            property_set_object(made, "imageData", bytes);
            property_set_new(made, "thumbnailImageData", bytes);
        }
    }
    made
}

/// Leaves a fetched contact only the keys of `mask`.
pub(super) fn restrict(contact: Id, mask: u64) {
    property_set(contact, MASK, mask);
}
