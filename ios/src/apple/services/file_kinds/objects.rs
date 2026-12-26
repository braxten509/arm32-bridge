//! `UTType`: kinds of file as objects, with Apple's ready-made ones such as `UTTypePNG`.
//!
//! Used by `crate::apple::register`, `super::names`, `super::providers` and file addresses.
//! Uses `super`'s list, `super::{functions, made_up}`, and `crate::apple::core_data::{collections, string}`.
//!
//! Main parts, in order: `register`, the one lasting object of each kind, making them, facts, how kinds relate,
//! and saving.

use std::collections::HashMap;
use std::sync::Mutex;

use super::functions::tags_of;
use super::{
    above, best_with_tag, find, is_fitting_tag, is_under, kinds_of_phone, made_up, with_tag, ENDING_CLASS, MIME_CLASS,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const PUBLIC_START: &str = "public.";
const USUAL_PARENT: &str = "public.data";
const IDENTIFIER_KEY: &str = "identifier";
/// The class pointer, then the address of the kind's `Facts`.
const OBJECT_SIZE: usize = 16;
const FACTS_OFFSET: usize = 8;

/// What an object says about its kind.
struct Facts {
    identifier: Id,
    name: String,
}

/// Registers the class and the ready-made kinds.
pub(super) fn register(registry: &mut Registry) {
    let class = define_class("UTType", "NSObject", OBJECT_SIZE);
    class_methods(
        class,
        &[
            ("typeWithIdentifier:", with_identifier as usize),
            ("typeWithIdentifier:allowUndeclared:", with_identifier_or_any as usize),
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
            ("typeWithFilenameExtension:", with_ending as usize),
            (
                "typeWithFilenameExtension:conformingToType:",
                with_ending_under as usize,
            ),
            ("typeWithMIMEType:", with_mime_name as usize),
            ("typeWithMIMEType:conformingToType:", with_mime_name_under as usize),
            ("typeWithTag:tagClass:conformingToType:", with_one_tag as usize),
            ("typesWithTag:tagClass:conformingToType:", all_with_tag as usize),
            ("supportsSecureCoding", yes as usize),
        ],
    );
    methods(
        class,
        &[
            ("identifier", identifier as usize),
            ("description", identifier as usize),
            ("debugDescription", debug_description as usize),
            ("preferredFilenameExtension", preferred_ending as usize),
            ("preferredMIMEType", preferred_mime_name as usize),
            ("localizedDescription", words as usize),
            ("version", nothing as usize),
            ("referenceURL", address as usize),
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
            ("encodeWithCoder:", encode as usize),
            ("initWithCoder:", init_with_coder as usize),
        ],
    );
    // The game's own kinds can't be asked for yet: it isn't loaded.
    for kind in kinds_of_phone().filter(|kind| !kind.constant.is_empty()) {
        registry.data(kind.constant, leak(lasting_object(kind.identifier)));
    }
}

// ----- The one object of each kind -----

pub(crate) fn object_of(identifier: &str) -> Id {
    lasting_object(find(identifier).map_or(identifier, |kind| kind.identifier))
}

fn lasting_object(identifier: &str) -> Id {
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
    if object == 0 || !runtime::is_kind_of(object, runtime::class_named("UTType")) {
        return None;
    }
    unsafe { (*((object + FACTS_OFFSET) as *const *const Facts)).as_ref() }
}

/// The identifier of a kind's object, or nothing for anything else.
pub(crate) fn name_of(object: Id) -> &'static str {
    facts(object).map_or("", |facts| facts.name.as_str())
}

/// The parent a call names, or `None` for nil.
fn parent_name(object: Id) -> Option<&'static str> {
    Some(name_of(object)).filter(|name| !name.is_empty())
}

// ----- Making them -----

extern "C" fn with_any_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    match identifier {
        0 => 0,
        _ => object_of(&string::get(identifier)),
    }
}

/// Only kinds the phone or the game declares, and made-up ones.
extern "C" fn with_identifier(_: Class, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let name = string::get(identifier);
    let is_known = find(&name).is_some() || made_up::is_made_up(&name);
    if is_known {
        object_of(&name)
    } else {
        0
    }
}

extern "C" fn with_identifier_or_any(class: Class, selector: Sel, identifier: Id, allows_any: bool) -> Id {
    if allows_any {
        with_any_identifier(class, selector, identifier)
    } else {
        with_identifier(class, selector, identifier)
    }
}

fn best(tag: Id, class: &str, parent: Option<&str>) -> Id {
    let found = (tag != 0).then(|| best_with_tag(class, &string::get(tag), parent));
    found.flatten().map_or(0, |name| object_of(&name))
}

extern "C" fn with_ending(_: Class, _: Sel, ending: Id) -> Id {
    best(ending, ENDING_CLASS, Some(USUAL_PARENT))
}

extern "C" fn with_ending_under(_: Class, _: Sel, ending: Id, parent: Id) -> Id {
    best(ending, ENDING_CLASS, parent_name(parent))
}

extern "C" fn with_mime_name(_: Class, _: Sel, mime_name: Id) -> Id {
    best(mime_name, MIME_CLASS, Some(USUAL_PARENT))
}

extern "C" fn with_mime_name_under(_: Class, _: Sel, mime_name: Id, parent: Id) -> Id {
    best(mime_name, MIME_CLASS, parent_name(parent))
}

extern "C" fn with_one_tag(_: Class, _: Sel, tag: Id, class: Id, parent: Id) -> Id {
    match class {
        0 => 0,
        _ => best(tag, &string::get(class), parent_name(parent)),
    }
}

extern "C" fn all_with_tag(_: Class, _: Sel, tag: Id, class: Id, parent: Id) -> Id {
    let mut found = Vec::new();
    if tag != 0 && class != 0 {
        let (tag, class, parent) = (string::get(tag), string::get(class), parent_name(parent));
        let fits = |name: &str| parent.is_none_or(|parent| is_under(name, parent));
        if is_fitting_tag(&class, &tag) {
            let known = with_tag(&class, &tag).filter(|kind| fits(kind.identifier));
            found.extend(known.map(|kind| object_of(kind.identifier)));
            if found.is_empty() {
                found.push(object_of(&made_up::identifier(&class, &tag, parent)));
            }
        }
    }
    collections::array_autoreleased(&found)
}

// ----- Facts -----

extern "C" fn yes(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn nothing(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    facts(this).map_or(0, |facts| facts.identifier)
}

extern "C" fn debug_description(this: Id, _: Sel) -> Id {
    let name = name_of(this);
    let (origin, standing) = match (is_dynamic(this, 0), is_declared(this, 0)) {
        (true, _) => ("dynamic", "not declared"),
        (_, true) => ("not dynamic", "declared"),
        _ => ("not dynamic", "not declared"),
    };
    string::hand_out(&format!("<UTType {this:#x}> {name} ({origin}, {standing})"))
}

fn text_or_nil(text: Option<&str>) -> Id {
    text.filter(|text| !text.is_empty()).map_or(0, string::hand_out)
}

extern "C" fn preferred_ending(this: Id, _: Sel) -> Id {
    text_or_nil(tags_of(name_of(this), ENDING_CLASS).first().map(String::as_str))
}

extern "C" fn preferred_mime_name(this: Id, _: Sel) -> Id {
    text_or_nil(tags_of(name_of(this), MIME_CLASS).first().map(String::as_str))
}

extern "C" fn words(this: Id, _: Sel) -> Id {
    text_or_nil(find(name_of(this)).map(|kind| kind.words))
}

extern "C" fn address(this: Id, _: Sel) -> Id {
    match text_or_nil(find(name_of(this)).map(|kind| kind.address)) {
        0 => 0,
        text => runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text]),
    }
}

extern "C" fn tags(this: Id, _: Sel) -> Id {
    let name = name_of(this);
    let mut classes = vec![ENDING_CLASS.to_string(), MIME_CLASS.to_string()];
    if let Some((class, _)) = made_up::tag_of(name).filter(|(class, _)| !classes.contains(class)) {
        classes.push(class);
    }
    let mut pairs = Vec::new();
    for class in classes {
        let own: Vec<Id> = tags_of(name, &class).iter().map(|tag| string::hand_out(tag)).collect();
        if !own.is_empty() {
            pairs.push((string::hand_out(&class), collections::array_autoreleased(&own)));
        }
    }
    counted::autorelease(collections::dictionary_from(&pairs))
}

extern "C" fn is_dynamic(this: Id, _: Sel) -> bool {
    made_up::is_made_up(name_of(this))
}

/// A kind the game says it brings counts, even if its list of facts has no word of it.
extern "C" fn is_declared(this: Id, _: Sel) -> bool {
    !is_dynamic(this, 0)
}

extern "C" fn is_public(this: Id, _: Sel) -> bool {
    name_of(this).starts_with(PUBLIC_START)
}

// ----- How kinds relate -----

extern "C" fn supertypes(this: Id, _: Sel) -> Id {
    let objects: Vec<Id> = above(name_of(this)).iter().map(|name| object_of(name)).collect();
    let list = collections::array_autoreleased(&objects);
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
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

/// The same kind is always the same object.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    this
}

// ----- Saving -----

extern "C" fn encode(this: Id, _: Sel, coder: Id) {
    let key = string::hand_out(IDENTIFIER_KEY);
    runtime::send(coder, "encodeObject:forKey:", &[identifier(this, 0), key]);
}

/// Gives nothing for a kind this program doesn't know.
extern "C" fn init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    counted::release(this);
    with_identifier(0, 0, collections::saved_object(coder, IDENTIFIER_KEY, &["NSString"]))
}
