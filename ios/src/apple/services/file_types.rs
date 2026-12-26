//! `UTType`: file types as objects, with Apple's ready-made ones such as `UTTypePNG`.
//!
//! Used by `crate::apple::register`, and by `super::uniform_type_facts` for its table. Uses
//! `super::uniform_types` for tags and made-up types, and `crate::apple::core_data`.
//!
//! Main parts, in order: the table read from `file_types.tsv`, the facts of one type, `register`,
//! finding a type's object, and the class's methods. There is one lasting object per identifier.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::uniform_type_facts::{all_identifiers, all_tags};
use super::uniform_types::{conforms, tag_for_identifier, EXTENSION_CLASS, MIME_CLASS, TYPES};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const TABLE: &str = include_str!("file_types.tsv");
const DYNAMIC_START: &str = "dyn.";
const PUBLIC_START: &str = "public.";
/// The class pointer, then the address of the type's `Facts`.
const OBJECT_SIZE: usize = 16;
const FACTS_OFFSET: usize = 8;

/// One line of the table.
pub(super) struct KnownType {
    symbol: &'static str,
    pub(super) identifier: &'static str,
    extension: &'static str,
    mime_type: &'static str,
    pub(super) words: &'static str,
    parents: &'static str,
}

/// What an object says about its type.
struct Facts {
    identifier: Id,
    name: String,
}

/// The table's types.
pub(super) fn known_types() -> &'static [KnownType] {
    static TYPES: OnceLock<Vec<KnownType>> = OnceLock::new();
    TYPES.get_or_init(|| {
        let lines = TABLE.lines().filter(|line| !line.starts_with('#'));
        lines
            .map(|line| {
                let mut columns = line.split('\t');
                let mut next = || columns.next().unwrap_or("");
                KnownType {
                    symbol: next(),
                    identifier: next(),
                    extension: next(),
                    mime_type: next(),
                    words: next(),
                    parents: next(),
                }
            })
            .collect()
    })
}

/// The table's line of an identifier in any case.
pub(super) fn known_type(identifier: &str) -> Option<&'static KnownType> {
    known_types()
        .iter()
        .find(|known| known.identifier.eq_ignore_ascii_case(identifier))
}

/// Registers the class and the ready-made types.
pub fn register(registry: &mut Registry) {
    let class = define_class("UTType", "NSObject", OBJECT_SIZE);
    class_methods(
        class,
        &[
            ("typeWithIdentifier:", with_identifier as usize),
            ("exportedTypeWithIdentifier:", with_any_identifier as usize),
            (
                "exportedTypeWithIdentifier:conformingToType:",
                with_any_identifier as usize,
            ),
            ("importedTypeWithIdentifier:", with_any_identifier as usize),
            (
                "importedTypeWithIdentifier:conformingToType:",
                with_any_identifier as usize,
            ),
            ("typeWithFilenameExtension:", with_extension as usize),
            (
                "typeWithFilenameExtension:conformingToType:",
                with_extension_under as usize,
            ),
            ("typeWithMIMEType:", with_mime_type as usize),
            ("typeWithMIMEType:conformingToType:", with_mime_type_under as usize),
            ("typeWithTag:tagClass:conformingToType:", with_tag as usize),
            ("typesWithTag:tagClass:conformingToType:", all_with_tag as usize),
            ("supportsSecureCoding", yes as usize),
        ],
    );
    methods(
        class,
        &[
            ("identifier", identifier as usize),
            ("description", identifier as usize),
            ("preferredFilenameExtension", preferred_extension as usize),
            ("preferredMIMEType", preferred_mime_type as usize),
            ("localizedDescription", words as usize),
            ("tags", tags as usize),
            ("supertypes", supertypes as usize),
            ("isDynamic", is_dynamic as usize),
            ("isDeclared", is_declared as usize),
            ("isPublicType", is_public as usize),
            ("conformsToType:", conforms_to as usize),
            ("isSubtypeOfType:", is_below as usize),
            ("isSupertypeOfType:", is_above as usize),
            ("copyWithZone:", itself as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
        ],
    );
    for known in known_types() {
        registry.data(known.symbol, leak(object_of(known.identifier)));
    }
}

/// The one object of an identifier.
fn object_of(identifier: &str) -> Id {
    static OBJECTS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);
    let mut objects = OBJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = identifier.to_ascii_lowercase();
    *objects.get_or_insert_with(HashMap::new).entry(key).or_insert_with(|| {
        let object = runtime::alloc_instance(runtime::class_named("UTType"));
        let facts = leak(Facts {
            identifier: string::make(identifier),
            name: identifier.to_string(),
        });
        unsafe { *((object + FACTS_OFFSET) as *mut usize) = facts };
        object
    })
}

fn facts(object: Id) -> Option<&'static Facts> {
    if !runtime::is_kind_of(object, runtime::class_named("UTType")) {
        return None;
    }
    unsafe { (*((object + FACTS_OFFSET) as *const *const Facts)).as_ref() }
}

fn name_of(object: Id) -> &'static str {
    facts(object).map_or("", |facts| facts.name.as_str())
}

fn is_known(name: &str) -> bool {
    known_type(name).is_some() || TYPES.iter().any(|kind| kind.identifier.eq_ignore_ascii_case(name))
}

/// Whether `name` is under `parent`, or the same.
pub(super) fn is_under(name: &str, parent: &str) -> bool {
    name.eq_ignore_ascii_case(parent)
        || known_type(name).is_some_and(|known| known.parents.split(' ').any(|above| above == parent))
        || conforms(name, parent)
}

/// A name as a host string that the pool frees.
fn text(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn with_any_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    object_of(&string::get(identifier))
}

extern "C" fn with_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let name = string::get(identifier);
    if is_known(&name) || name.starts_with(DYNAMIC_START) {
        object_of(&name)
    } else {
        0
    }
}

/// The types with a tag, best first: under `parent` if one is given, else a made-up one.
fn found(tag: Id, class: &str, parent: Id) -> Vec<Id> {
    if tag == 0 {
        return Vec::new();
    }
    let wanted = string::get(tag);
    let above = if parent == 0 { "" } else { name_of(parent) };
    let fits = |name: &str| above.is_empty() || is_under(name, above);
    let ready = known_types().iter().filter(|known| {
        let own = match class {
            EXTENSION_CLASS => known.extension,
            MIME_CLASS => known.mime_type,
            _ => "",
        };
        !own.is_empty() && own.eq_ignore_ascii_case(&wanted) && fits(known.identifier)
    });
    let mut names: Vec<String> = ready.map(|known| known.identifier.to_string()).collect();
    let conforming_to = if above.is_empty() { 0 } else { text(above) };
    let others = counted::autorelease(all_identifiers(text(class), tag, conforming_to));
    for other in collections::array_items(others).into_iter().map(string::get) {
        let made_up = other.starts_with(DYNAMIC_START);
        let wanted = if made_up { names.is_empty() } else { fits(&other) };
        if wanted && !names.contains(&other) {
            names.push(other);
        }
    }
    names.iter().map(|name| object_of(name)).collect()
}

fn best(tag: Id, class: &str, parent: Id) -> Id {
    found(tag, class, parent).first().copied().unwrap_or(0)
}

extern "C" fn with_extension(_: Class, _: Sel, extension: Id) -> Id {
    best(extension, EXTENSION_CLASS, 0)
}

extern "C" fn with_extension_under(_: Class, _: Sel, extension: Id, parent: Id) -> Id {
    best(extension, EXTENSION_CLASS, parent)
}

extern "C" fn with_mime_type(_: Class, _: Sel, mime_type: Id) -> Id {
    best(mime_type, MIME_CLASS, 0)
}

extern "C" fn with_mime_type_under(_: Class, _: Sel, mime_type: Id, parent: Id) -> Id {
    best(mime_type, MIME_CLASS, parent)
}

extern "C" fn with_tag(_: Class, _: Sel, tag: Id, class: Id, parent: Id) -> Id {
    best(tag, &string::get(class), parent)
}

extern "C" fn all_with_tag(_: Class, _: Sel, tag: Id, class: Id, parent: Id) -> Id {
    counted::autorelease(collections::array_from(&found(tag, &string::get(class), parent)))
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    facts(this).map_or(0, |facts| facts.identifier)
}

/// The table's tag, or the first one another list knows.
fn preferred(this: Id, class: &str, of_table: fn(&KnownType) -> &'static str) -> Id {
    match known_type(name_of(this)).map(of_table) {
        Some("") => 0,
        Some(tag) => text(tag),
        None => counted::autorelease(tag_for_identifier(identifier(this, 0), text(class))),
    }
}

extern "C" fn preferred_extension(this: Id, _: Sel) -> Id {
    preferred(this, EXTENSION_CLASS, |known| known.extension)
}

extern "C" fn preferred_mime_type(this: Id, _: Sel) -> Id {
    preferred(this, MIME_CLASS, |known| known.mime_type)
}

extern "C" fn words(this: Id, _: Sel) -> Id {
    known_type(name_of(this)).map_or(0, |known| text(known.words))
}

extern "C" fn tags(this: Id, _: Sel) -> Id {
    let mut pairs = Vec::new();
    for (class, one) in [
        (EXTENSION_CLASS, preferred_extension(this, 0)),
        (MIME_CLASS, preferred_mime_type(this, 0)),
    ] {
        let several = counted::autorelease(all_tags(identifier(this, 0), text(class)));
        if several != 0 {
            pairs.push((text(class), several));
        } else if one != 0 {
            pairs.push((text(class), counted::autorelease(collections::array_from(&[one]))));
        }
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn supertypes(this: Id, _: Sel) -> Id {
    let above = known_type(name_of(this)).map_or("", |known| known.parents);
    let objects: Vec<Id> = above.split_whitespace().map(object_of).collect();
    let list = counted::autorelease(collections::array_from(&objects));
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
}

extern "C" fn is_dynamic(this: Id, _: Sel) -> bool {
    name_of(this).starts_with(DYNAMIC_START)
}

extern "C" fn is_declared(this: Id, _: Sel) -> bool {
    is_known(name_of(this))
}

extern "C" fn is_public(this: Id, _: Sel) -> bool {
    name_of(this).starts_with(PUBLIC_START)
}

extern "C" fn conforms_to(this: Id, _: Sel, other: Id) -> bool {
    facts(other).is_some_and(|other| is_under(name_of(this), &other.name))
}

extern "C" fn is_below(this: Id, _: Sel, other: Id) -> bool {
    this != other && conforms_to(this, 0, other)
}

extern "C" fn is_above(this: Id, _: Sel, other: Id) -> bool {
    is_below(other, 0, this)
}

/// One object per type: the same type is the same object.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    this
}
