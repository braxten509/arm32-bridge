//! `CKRecord` and its `encryptedValues`: what a game fills in, saves and gets back.
//!
//! Used by games and by `database`'s callers. Uses `fields` for the values' plain form, `store` for
//! stored files, and `shared::{described, object, properties}`.
//!
//! Main parts, in order: `register`, records to and from the database, the values' methods, the
//! system fields, the encrypted values, copying and archiving.

use super::database::{Incoming, Record};
use super::errors::{self, CloudError};
use super::fields::{self, field_of, Field};
use super::{
    blank, complain, held, hold, hold_copy, is_kind, items, list, named, plain_name, refuse, store, string_of, swept,
    text, MOST_LETTERS,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{decode_part, describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const VALUES: &str = "record.values";
const KEYS: &str = "record.keys";
const CHANGED: &str = "record.changed";
const SECRET: &str = "record.secret";
const OWNER: &str = "record.of";
/// Names that stand for a record's own facts, which no value may take.
const RESERVED: [&str; 8] = [
    "recordType",
    "recordID",
    "creationDate",
    "creatorUserRecordID",
    "modificationDate",
    "lastModifiedUserRecordID",
    "recordChangeTag",
    "etag",
];
/// The one type with a dot in it: the server's own, for a share.
const SHARE_TYPE: &str = "cloudkit.share";
/// The record's own facts, by the names it is asked and archived by.
const FACTS: [&str; 9] = [
    "recordType",
    "recordID",
    "recordChangeTag",
    "creationDate",
    "modificationDate",
    "creatorUserRecordID",
    "lastModifiedUserRecordID",
    "parent",
    "share",
];
/// The names the server knows the same facts by, as queries use them.
const SERVER_NAMES: [(&str, &str); 7] = [
    ("___recordID", "recordID"),
    ("___createTime", "creationDate"),
    ("___modTime", "modificationDate"),
    ("___createdBy", "creatorUserRecordID"),
    ("___modifiedBy", "lastModifiedUserRecordID"),
    ("___parent", "parent"),
    ("___share", "share"),
];

const CLASSES: &[Described] = &[
    Described {
        name: "CKRecord",
        properties: &[
            ("recordType", Copied),
            ("recordID", Copied),
            ("recordChangeTag", Copied),
            ("creationDate", Copied),
            ("modificationDate", Copied),
            ("creatorUserRecordID", Copied),
            ("lastModifiedUserRecordID", Copied),
            ("parent", Copied),
            ("share", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CKEncryptedRecordValues",
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    let record = runtime::class_named("CKRecord");
    swept(record);
    swept(runtime::class_named("CKEncryptedRecordValues"));
    methods(
        record,
        &[
            ("initWithRecordType:", new_record as usize),
            ("initWithRecordType:recordID:", new_record_as as usize),
            ("initWithRecordType:zoneID:", new_record_in as usize),
            ("objectForKey:", value_for as usize),
            ("objectForKeyedSubscript:", value_for as usize),
            ("valueForKey:", value_for as usize),
            ("setObject:forKey:", set_value as usize),
            ("setObject:forKeyedSubscript:", set_value as usize),
            ("setValue:forKey:", set_value as usize),
            ("allKeys", all_keys as usize),
            ("changedKeys", changed_keys as usize),
            ("allTokens", all_tokens as usize),
            ("setParent:", set_parent as usize),
            ("setParentReferenceFromRecord:", parent_from_record as usize),
            ("setParentReferenceFromRecordID:", parent_from_id as usize),
            ("encryptedValues", encrypted_values as usize),
            ("copyWithZone:", copy as usize),
            ("encodeWithCoder:", encode as usize),
            ("encodeSystemFieldsWithCoder:", encode_system_fields as usize),
            ("initWithCoder:", decode as usize),
        ],
    );
    class_methods(record, &[("supportsSecureCoding", super::yes as usize)]);
    methods(
        runtime::class_named("CKEncryptedRecordValues"),
        &[
            ("objectForKey:", secret_for as usize),
            ("objectForKeyedSubscript:", secret_for as usize),
            ("setObject:forKey:", set_secret as usize),
            ("setObject:forKeyedSubscript:", set_secret as usize),
            ("allKeys", secret_keys as usize),
            ("changedKeys", changed_secret_keys as usize),
        ],
    );
}

// ----- To and from the database -----

/// A record as plain data, for the database to save.
pub(super) fn snapshot(record: Id) -> Result<Incoming, CloudError> {
    let key = fields::key_of(runtime::send(record, "recordID", &[]))
        .ok_or_else(|| errors::error(errors::INVALID_ARGUMENTS, "A record needs a record ID"))?;
    let secret = names_in(record, SECRET);
    let mut values = Vec::new();
    for name in names_in(record, KEYS) {
        let value = field_of(raw(record, text(&name)));
        let field = value.filter(one_kind).ok_or_else(|| {
            errors::error(
                errors::INVALID_ARGUMENTS,
                &format!("invalid attribute value type for '{name}'"),
            )
        })?;
        let hidden = secret.contains(&name);
        values.push((name, field, hidden));
    }
    let tag = runtime::send(record, "recordChangeTag", &[]);
    let parent = runtime::send(record, "parent", &[]);
    Ok(Incoming {
        kind: string_of(runtime::send(record, "recordType", &[])),
        key,
        tag: (tag != 0).then(|| string_of(tag)),
        values,
        changed: names_in(record, CHANGED),
        parent: super::shared_classes::link_of(parent),
    })
}

/// A list's members must all be of one kind.
fn one_kind(field: &Field) -> bool {
    match field {
        Field::List(members) => members
            .windows(2)
            .all(|pair| std::mem::discriminant(&pair[0]) == std::mem::discriminant(&pair[1])),
        _ => true,
    }
}

/// A new record object for a stored one, with only the `wanted` values if any are named.
///
/// Stored files are copied out only with a `place`; without one, for a search, they are left out.
pub(super) fn from_stored(stored: &Record, place: Option<&store::Place>, wanted: Option<&[String]>) -> Id {
    let record = fields::record_shell(&stored.kind, &stored.key);
    settle(record, stored);
    let asset_path = |name: &str| place.map_or_else(String::new, |place| store::staged(place, name));
    for (name, field, hidden) in &stored.values {
        if wanted.is_some_and(|wanted| !wanted.contains(name)) || (place.is_none() && matches!(field, Field::Asset(_)))
        {
            continue;
        }
        put(record, name, fields::object_of(field, &asset_path), *hidden);
    }
    if let Some(parent) = &stored.parent {
        hold(record, "parent", super::shared_classes::reference_object(parent));
    }
    record
}

/// Gives a saved record what the server set, and forgets what was changed.
pub(super) fn settle(record: Id, stored: &Record) {
    hold(record, "recordChangeTag", text(&stored.tag));
    hold(record, "creationDate", super::date(stored.created));
    hold(record, "modificationDate", super::date(stored.modified));
    let user = fields::id_object(&super::account::user_key());
    hold(record, "creatorUserRecordID", user);
    hold(record, "lastModifiedUserRecordID", user);
    runtime::send(changed(record), "removeAllObjects", &[]);
}

// ----- The values -----

/// The record's dictionary or list under `key`, made when first asked for.
fn part(record: Id, key: &'static str, class: &str) -> Id {
    match held(record, key) {
        0 => {
            let made = runtime::send(runtime::class_named(class), "new", &[]);
            hold(record, key, made);
            counted::release(made);
            made
        }
        made => made,
    }
}

fn values(record: Id) -> Id {
    part(record, VALUES, "NSMutableDictionary")
}

fn changed(record: Id) -> Id {
    part(record, CHANGED, "NSMutableArray")
}

fn names_in(record: Id, key: &'static str) -> Vec<String> {
    items(held(record, key)).into_iter().map(string_of).collect()
}

fn raw(record: Id, key: Id) -> Id {
    match held(record, VALUES) {
        0 => 0,
        all => runtime::send(all, "objectForKey:", &[key]),
    }
}

fn include(list: Id, name: Id) {
    if runtime::send(list, "containsObject:", &[name]) & 0xFF == 0 {
        runtime::send(list, "addObject:", &[name]);
    }
}

/// Keeps a value without any check.
fn put(record: Id, name: &str, value: Id, hidden: bool) {
    let key = string::make(name);
    runtime::send(values(record), "setObject:forKey:", &[value, key]);
    include(part(record, KEYS, "NSMutableArray"), key);
    if hidden {
        include(part(record, SECRET, "NSMutableArray"), key);
    }
    counted::release(key);
}

/// Whether a value may be kept under this name. Raises when it may not.
fn valid_key(name: &str) -> bool {
    // A share's title and picture are kept under names of the server's own.
    if name.starts_with("cloudkit.") {
        return true;
    }
    let wrong = if name.is_empty() {
        "recordKey can not be empty".to_string()
    } else if RESERVED.contains(&name) {
        format!("\"{name}\" is a reserved key name")
    } else if name.len() > MOST_LETTERS {
        format!("recordKey ({name}) is too long")
    } else if !plain_name(name) {
        format!("recordKey ({name}) contains invalid characters")
    } else {
        return true;
    };
    refuse(wrong);
    false
}

/// Whether the value is one a record can hold, in the store asked for. Raises when it is not.
fn valid_value(value: Id, hidden: bool) -> bool {
    let class = string::describe_class_of(value);
    if hidden && (is_kind(value, "CKReference") || is_kind(value, "CKAsset")) {
        refuse(format!("Illegal value of type {class} for the encrypted store"));
        return false;
    }
    if collections::is_array(value) {
        let members = items(value);
        if members.iter().any(|&member| collections::is_array(member)) {
            let all = string::describe(value);
            complain(format!("Nested arrays are not allowed as CKRecord value: {all}"));
            return false;
        }
        let kind = |member: Id| field_of(member).map(|field| std::mem::discriminant(&field));
        if let Some(&other) = members.iter().find(|&&member| kind(member) != kind(members[0])) {
            let all = string::describe(value);
            let (one, two) = (string::describe_class_of(other), string::describe_class_of(members[0]));
            complain(format!("Array members can't be mixed class: {all} ({one} != {two})"));
            return false;
        }
    }
    if !fields::allowed(value) {
        refuse(format!("Objects of class {class} cannot be set on CKRecordValueStore"));
        return false;
    }
    true
}

/// Sets or, with nil, removes a value. A name stays in the store it was first put in.
fn change(record: Id, value: Id, key: Id, hidden: bool) {
    let name = string_of(key);
    if !valid_key(&name) {
        return;
    }
    let existed = raw(record, key) != 0;
    if value == 0 {
        if existed {
            runtime::send(values(record), "removeObjectForKey:", &[key]);
            for list in [KEYS, SECRET] {
                runtime::send(held(record, list), "removeObject:", &[key]);
            }
        }
        include(changed(record), key);
        return;
    }
    if existed && names_in(record, SECRET).contains(&name) != hidden {
        let both = "on both CKRecord and -[CKRecord encryptedValues]";
        return refuse(format!("You cannot set the same key {name} {both}"));
    }
    if !valid_value(value, hidden) {
        return;
    }
    let copied = string::is_string(value) || collections::is_array(value) || is_kind(value, "NSData");
    let kept = if copied {
        runtime::send(value, "copy", &[])
    } else {
        value
    };
    put(record, &name, kept, hidden);
    include(changed(record), key);
    if copied {
        counted::release(kept);
    }
}

/// The record's own fact of this name, by the game's name for it or the server's.
fn fact_named(name: &str) -> Option<&'static str> {
    SERVER_NAMES
        .iter()
        .find(|(server, _)| *server == name)
        .map(|(_, fact)| *fact)
        .or_else(|| FACTS.into_iter().find(|fact| *fact == name))
}

/// The value under a name, if it is in the store asked for.
fn kept_value(record: Id, key: Id, hidden: bool) -> Id {
    if key == 0 || names_in(record, SECRET).contains(&string_of(key)) != hidden {
        return 0;
    }
    raw(record, key)
}

/// The record's own facts go by their names here too.
extern "C" fn value_for(this: Id, _: Sel, key: Id) -> Id {
    match fact_named(&string_of(key)) {
        Some(fact) => runtime::send(this, fact, &[]),
        None => kept_value(this, key, false),
    }
}

extern "C" fn set_value(this: Id, _: Sel, value: Id, key: Id) {
    change(this, value, key, false);
}

fn copy_of_list(record: Id, key: &'static str) -> Id {
    list(&items(held(record, key)))
}

extern "C" fn all_keys(this: Id, _: Sel) -> Id {
    copy_of_list(this, KEYS)
}

extern "C" fn changed_keys(this: Id, _: Sel) -> Id {
    copy_of_list(this, CHANGED)
}

/// The words in the record's texts, which a search for words looks through.
pub(super) fn words_of(record: Id) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for key in items(held(record, KEYS)) {
        let value = kept_value(record, key, false);
        let texts = if collections::is_array(value) {
            items(value)
        } else {
            vec![value]
        };
        for one in texts.into_iter().filter(|&one| one != 0 && string::is_string(one)) {
            let whole = string::get(one).to_lowercase();
            for word in whole.split(|letter: char| !letter.is_alphanumeric() && letter != '_') {
                if !word.is_empty() && !words.iter().any(|known| known == word) {
                    words.push(word.to_string());
                }
            }
        }
    }
    words
}

extern "C" fn all_tokens(this: Id, _: Sel) -> Id {
    let words: Vec<Id> = words_of(this).iter().map(|word| text(word)).collect();
    list(&words)
}

// ----- The parent -----

/// A record's parent must lie in its zone and must not take the record with it.
extern "C" fn set_parent(this: Id, _: Sel, parent: Id) {
    let mine = fields::key_of(runtime::send(this, "recordID", &[]));
    if let (Some(link), Some(mine)) = (super::shared_classes::link_of(parent), mine) {
        let wrong = if link.cascades {
            "Parent references must be CKReferenceActionNone"
        } else if (link.target.zone, link.target.owner) != (mine.zone, mine.owner) {
            "Parent record must be in the same zone as the current record"
        } else {
            ""
        };
        if !wrong.is_empty() {
            return collections::raise_named("NSInternalInconsistencyException", wrong.to_string());
        }
    }
    hold_copy(this, "parent", parent);
}

fn set_parent_to(record: Id, selector: Sel, target: Id) {
    let parent = match fields::key_of(target) {
        Some(target) => super::shared_classes::reference_object(&fields::Link {
            target,
            cascades: false,
        }),
        None => 0,
    };
    set_parent(record, selector, parent);
}

extern "C" fn parent_from_record(this: Id, selector: Sel, record: Id) {
    let target = if record == 0 {
        0
    } else {
        runtime::send(record, "recordID", &[])
    };
    set_parent_to(this, selector, target);
}

extern "C" fn parent_from_id(this: Id, selector: Sel, record_id: Id) {
    set_parent_to(this, selector, record_id);
}

// ----- Making records -----

extern "C" fn new_record(this: Id, selector: Sel, kind: Id) -> Id {
    new_record_in(this, selector, kind, 0)
}

/// A record without a name of its own gets one nobody else has.
extern "C" fn new_record_in(this: Id, selector: Sel, kind: Id, zone: Id) -> Id {
    let number = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let name = string_of(runtime::send(number, "UUIDString", &[]));
    let zone = if zone == 0 {
        super::names::zone_id(super::DEFAULT_ZONE, super::CURRENT_USER)
    } else {
        zone
    };
    new_record_as(this, selector, kind, super::names::record_id(&name, zone))
}

extern "C" fn new_record_as(this: Id, _: Sel, kind: Id, record_id: Id) -> Id {
    if !named("recordType", kind) {
        return 0;
    }
    let words = string_of(kind);
    if words != SHARE_TYPE && !plain_name(&words) {
        complain(format!("recordType ({words}) contains invalid characters"));
        return 0;
    }
    if record_id == 0 {
        complain("recordID can not be nil".to_string());
        return 0;
    }
    runtime::send(this, "setRecordType:", &[kind]);
    hold(this, "recordID", record_id);
    this
}

// ----- The encrypted values -----

extern "C" fn encrypted_values(this: Id, _: Sel) -> Id {
    let values = blank("CKEncryptedRecordValues");
    hold(values, OWNER, this);
    values
}

extern "C" fn secret_for(this: Id, _: Sel, key: Id) -> Id {
    kept_value(held(this, OWNER), key, true)
}

extern "C" fn set_secret(this: Id, _: Sel, value: Id, key: Id) {
    change(held(this, OWNER), value, key, true);
}

fn secrets_among(record: Id, key: &'static str) -> Id {
    let secret = names_in(record, SECRET);
    let among: Vec<Id> = items(held(record, key))
        .into_iter()
        .filter(|&name| secret.contains(&string_of(name)))
        .collect();
    list(&among)
}

extern "C" fn secret_keys(this: Id, _: Sel) -> Id {
    secrets_among(held(this, OWNER), KEYS)
}

extern "C" fn changed_secret_keys(this: Id, _: Sel) -> Id {
    secrets_among(held(this, OWNER), CHANGED)
}

// ----- Copying and archiving -----

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    // A share's copy must stay a share.
    let class = runtime::lock().class_of(this);
    let made = runtime::alloc_instance(class);
    for fact in FACTS {
        hold(made, fact, runtime::send(this, fact, &[]));
    }
    for key in [VALUES, KEYS, CHANGED, SECRET] {
        let original = held(this, key);
        if original != 0 {
            let copied = runtime::send(original, "mutableCopy", &[]);
            hold(made, key, copied);
            counted::release(copied);
        }
    }
    made
}

fn save(coder: Id, key: &str, value: Id) {
    if value != 0 {
        runtime::send(coder, "encodeObject:forKey:", &[value, text(key)]);
    }
}

fn load(coder: Id, key: &str) -> Id {
    decode_part(coder, text(key))
}

extern "C" fn encode_system_fields(this: Id, _: Sel, coder: Id) {
    for fact in FACTS {
        save(coder, fact, runtime::send(this, fact, &[]));
    }
}

extern "C" fn encode(this: Id, selector: Sel, coder: Id) {
    encode_system_fields(this, selector, coder);
    for key in [VALUES, KEYS, CHANGED, SECRET] {
        save(coder, key, held(this, key));
    }
}

extern "C" fn decode(this: Id, _: Sel, coder: Id) -> Id {
    for fact in FACTS {
        hold(this, fact, load(coder, fact));
    }
    for (key, class) in [
        (VALUES, "NSMutableDictionary"),
        (KEYS, "NSMutableArray"),
        (CHANGED, "NSMutableArray"),
        (SECRET, "NSMutableArray"),
    ] {
        let saved = load(coder, key);
        if saved != 0 {
            let kind = if class == "NSMutableArray" {
                "addObjectsFromArray:"
            } else {
                "addEntriesFromDictionary:"
            };
            runtime::send(part(this, key, class), kind, &[saved]);
        }
    }
    this
}
