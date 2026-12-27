//! `traitOverrides`: the object with which a program sets single traits, on a view or for a new collection.
//!
//! Used by `super::register`. Uses `super::{collection, inherited, kinds}`, `controls::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the set it changes, its messages, and collections made with a block.

use super::collection::{
    category_name, category_number, index_in, merge, object_of, own_value, set_of, single, single_own, Set, CATEGORY,
    CLASS, LANGUAGE, NOTHING, NUMBERS, SCALE, UNSPECIFIED,
};
use super::inherited::{self, set_for, OVERRIDES, OWNERS};
use super::kinds::{self, Kind};
use crate::apple::core_data::string;
use crate::apple::screens::controls::get_id;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CHANGER: &str = "_UITraitOverrides";
/// On a `CHANGER`: whose traits it changes, or 0 for those of a collection that is being made.
const OWNER: &str = "traitOwner";
const MADE: &str = "collectionBeingMade";
/// On an owner: its `CHANGER`.
const OWN_CHANGER: &str = "traitOverridesObject";

pub(super) fn register() {
    let class = define_class(CHANGER, "NSObject", 8);
    for (_, name) in NUMBERS {
        methods(
            class,
            &[
                (&super::collection::getter(name), number as usize),
                (&format!("set{name}:"), set_number as usize),
            ],
        );
    }
    methods(
        class,
        &[
            ("displayScale", scale as usize),
            ("setDisplayScale:", set_scale as usize),
            ("preferredContentSizeCategory", category as usize),
            ("setPreferredContentSizeCategory:", set_category as usize),
            ("typesettingLanguage", language as usize),
            ("setTypesettingLanguage:", set_language as usize),
            ("setCGFloatValue:forTrait:", set_real as usize),
            ("valueForCGFloatTrait:", real as usize),
            ("setNSIntegerValue:forTrait:", set_whole as usize),
            ("valueForNSIntegerTrait:", whole as usize),
            ("setObject:forTrait:", set_object as usize),
            ("objectForTrait:", object as usize),
            ("containsTrait:", contains as usize),
            ("removeTrait:", remove as usize),
        ],
    );
    let collection = runtime::class_named(CLASS);
    class_methods(collection, &[("traitCollectionWithTraits:", made_with as usize)]);
    methods(
        collection,
        &[
            ("traitCollectionByModifyingTraits:", changed_with as usize),
            ("traitCollectionByReplacingCGFloatValue:forTrait:", with_real as usize),
            (
                "traitCollectionByReplacingNSIntegerValue:forTrait:",
                with_whole as usize,
            ),
            ("traitCollectionByReplacingObject:forTrait:", with_object as usize),
        ],
    );
}

pub(super) fn register_owners() {
    for name in OWNERS {
        let owner = runtime::class_named(name);
        if owner != 0 {
            methods(owner, &[("traitOverrides", changer_of as usize)]);
        }
    }
}

// ----- The set it changes -----

extern "C" fn changer_of(this: Id, _: Sel) -> Id {
    if get_id(this, OWN_CHANGER) == 0 {
        let made = runtime::send(runtime::class_named(CHANGER), "new", &[]);
        property_set(made, OWNER, this as u64);
        property_set_object(this, OWN_CHANGER, made);
        counted::release(made);
    }
    get_id(this, OWN_CHANGER)
}

/// What the program set so far.
fn chosen(this: Id) -> Set {
    let collection = match get_id(this, OWNER) {
        0 => get_id(this, MADE),
        owner => get_id(owner, OVERRIDES),
    };
    if collection == 0 {
        NOTHING
    } else {
        set_of(collection)
    }
}

/// What a program reads: its own choice, else what the owner has anyway.
fn seen(this: Id) -> Set {
    match get_id(this, OWNER) {
        0 => chosen(this),
        owner => set_for(owner),
    }
}

fn choose(this: Id, set: Set) {
    let collection = object_of(set);
    match get_id(this, OWNER) {
        0 => property_set_object(this, MADE, collection),
        owner => inherited::set_overrides(owner, 0, collection),
    }
}

fn put(this: Id, set: Set) {
    choose(this, merge(chosen(this), set));
}

// ----- Its messages -----

extern "C" fn number(this: Id, selector: Sel) -> i64 {
    index_in(selector).map_or(0, |index| seen(this).traits[index])
}

extern "C" fn set_number(this: Id, selector: Sel, value: i64) {
    if let Some(index) = index_in(selector) {
        put(this, single(index, value));
    }
}

extern "C" fn scale(this: Id, _: Sel) -> f64 {
    f64::from_bits(seen(this).traits[SCALE] as u64)
}

extern "C" fn set_scale(this: Id, _: Sel, value: f64) {
    put(this, single(SCALE, value.to_bits() as i64));
}

extern "C" fn category(this: Id, _: Sel) -> Id {
    category_name(seen(this).traits[CATEGORY])
}

extern "C" fn set_category(this: Id, _: Sel, name: Id) {
    put(this, single(CATEGORY, category_number(name)));
}

extern "C" fn language(this: Id, _: Sel) -> Id {
    match own_value(seen(this), LANGUAGE) {
        0 => string::hand_out(""),
        language => language,
    }
}

extern "C" fn set_language(this: Id, _: Sel, language: Id) {
    put(this, single_own(LANGUAGE, language));
}

extern "C" fn set_real(this: Id, _: Sel, value: f64, class: Class) {
    put(this, kinds::set_with_real(class, value));
}

extern "C" fn real(this: Id, _: Sel, class: Class) -> f64 {
    kinds::real_in(seen(this), class)
}

extern "C" fn set_whole(this: Id, _: Sel, value: isize, class: Class) {
    put(this, kinds::set_with_whole(class, value));
}

extern "C" fn whole(this: Id, _: Sel, class: Class) -> isize {
    kinds::whole_in(seen(this), class)
}

extern "C" fn set_object(this: Id, _: Sel, value: Id, class: Class) {
    put(this, kinds::set_with_object(class, value));
}

extern "C" fn object(this: Id, _: Sel, class: Class) -> Id {
    kinds::object_in(seen(this), class)
}

extern "C" fn contains(this: Id, _: Sel, class: Class) -> bool {
    kinds::holds(chosen(this), class)
}

extern "C" fn remove(this: Id, _: Sel, class: Class) {
    let mut set = chosen(this);
    match Kind::of(class) {
        Kind::Number(index) => set.traits[index] = UNSPECIFIED[index],
        Kind::Scale => set.traits[SCALE] = UNSPECIFIED[SCALE],
        Kind::Category => set.traits[CATEGORY] = UNSPECIFIED[CATEGORY],
        kind if set.own != 0 => {
            let key = if kind == Kind::Language {
                LANGUAGE.to_string()
            } else {
                kinds::name_of(class)
            };
            let left = counted::autorelease(runtime::send(set.own, "mutableCopy", &[]));
            runtime::send(left, "removeObjectForKey:", &[string::hand_out(&key)]);
            set.own = if runtime::send(left, "count", &[]) == 0 {
                0
            } else {
                left
            };
        }
        _ => {}
    }
    choose(this, set);
}

// ----- Collections made with a block -----

/// The collection a program's block makes from another one.
fn made_from(collection: Id, block: usize) -> Id {
    let changer = counted::autorelease(runtime::send(runtime::class_named(CHANGER), "new", &[]));
    property_set_object(changer, MADE, collection);
    if block != 0 {
        // SAFETY: a `void (^)(id<UIMutableTraits>)`.
        let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
        call(block, changer);
    }
    object_of(chosen(changer))
}

extern "C" fn made_with(_: Class, _: Sel, block: usize) -> Id {
    made_from(0, block)
}

extern "C" fn changed_with(this: Id, _: Sel, block: usize) -> Id {
    made_from(this, block)
}

extern "C" fn with_real(this: Id, _: Sel, value: f64, class: Class) -> Id {
    object_of(merge(set_of(this), kinds::set_with_real(class, value)))
}

extern "C" fn with_whole(this: Id, _: Sel, value: isize, class: Class) -> Id {
    object_of(merge(set_of(this), kinds::set_with_whole(class, value)))
}

extern "C" fn with_object(this: Id, _: Sel, value: Id, class: Class) -> Id {
    object_of(merge(set_of(this), kinds::set_with_object(class, value)))
}
