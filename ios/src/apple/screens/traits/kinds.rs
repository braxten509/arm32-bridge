//! The classes iOS 17 has for the single traits, as `UITraitUserInterfaceStyle`, and those programs make.
//!
//! Used by `super::{register, changes, overrides}`. Uses `super::collection`, `core_data`, `shared::object` and
//! `apple_objects::runtime`.
//!
//! A program's own trait is a class too, with its `defaultValue`. Its values lie in a collection's dictionary
//! under the class's name.
//!
//! Main parts, in order: `Kind`, `register`, values in a set, comparing two sets, and lists of traits.

use super::collection::{
    category_name, category_number, own_value, read, single, single_own, Set, ACTIVE, CATEGORY, CLASS, CONTRAST, COUNT,
    GAMUT, IDIOM, LANGUAGE, LEVEL, NUMBERS, SCALE, STYLE, UNSPECIFIED, USUAL,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What a trait class stands for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    /// A whole number at a place.
    Number(usize),
    Scale,
    Category,
    Language,
    /// One of a program's own.
    Own,
}

const PLAIN: [(&str, Kind); 3] = [
    ("DisplayScale", Kind::Scale),
    ("PreferredContentSizeCategory", Kind::Category),
    ("TypesettingLanguage", Kind::Language),
];

impl Kind {
    pub(super) fn of(class: Class) -> Self {
        let name = name_of(class);
        let Some(name) = name.strip_prefix("UITrait") else {
            return Kind::Own;
        };
        let number = NUMBERS.iter().find(|(_, known)| *known == name);
        let plain = PLAIN.iter().find(|(known, _)| *known == name);
        match (number, plain) {
            (Some((index, _)), _) => Kind::Number(*index),
            (_, Some((_, kind))) => *kind,
            _ => Kind::Own,
        }
    }
}

pub(super) fn name_of(class: Class) -> String {
    runtime::lock().class_name(class)
}

pub(super) fn register() {
    let names = NUMBERS.iter().map(|(_, name)| *name).chain(PLAIN.map(|(name, _)| name));
    for name in names {
        let class = define_class(&format!("UITrait{name}"), "NSObject", 8);
        class_methods(
            class,
            &[
                ("defaultValue", usual_value as usize),
                ("identifier", identifier as usize),
                ("name", identifier as usize),
                ("affectsColorAppearance", affects_colors as usize),
            ],
        );
    }
    let class = runtime::class_named(CLASS);
    class_methods(
        class,
        &[
            ("systemTraitsAffectingColorAppearance", for_colors as usize),
            ("systemTraitsAffectingImageLookup", for_pictures as usize),
            ("traitCollectionWithCGFloatValue:forTrait:", with_real as usize),
            ("traitCollectionWithNSIntegerValue:forTrait:", with_whole as usize),
            ("traitCollectionWithObject:forTrait:", with_object as usize),
        ],
    );
    methods(
        class,
        &[
            ("valueForCGFloatTrait:", real_message as usize),
            ("valueForNSIntegerTrait:", whole_message as usize),
            ("objectForTrait:", object_message as usize),
            ("changedTraitsFromTraitCollection:", changed_from as usize),
        ],
    );
}

extern "C" fn usual_value(class: Class, _: Sel) -> usize {
    match Kind::of(class) {
        Kind::Number(index) => USUAL[index] as usize,
        Kind::Category => category_name(0),
        Kind::Language => string::hand_out(""),
        _ => 0,
    }
}

extern "C" fn identifier(class: Class, _: Sel) -> Id {
    string::hand_out(&name_of(class))
}

const COLORFUL: [usize; 5] = [STYLE, GAMUT, CONTRAST, LEVEL, ACTIVE];

extern "C" fn affects_colors(class: Class, _: Sel) -> bool {
    matches!(Kind::of(class), Kind::Number(index) if COLORFUL.contains(&index))
}

// ----- Values in a set -----

/// A class method of a program's trait that gives its usual value.
fn usual_of<Value: Copy>(class: Class) -> Option<Value> {
    const { assert!(std::mem::size_of::<extern "C" fn(Class, Sel) -> usize>() == std::mem::size_of::<usize>()) }
    let selector = runtime::sel("defaultValue");
    runtime::imp_for(class, selector).map(|function| {
        let ask: extern "C" fn(Class, Sel) -> Value = unsafe { std::mem::transmute(function) };
        ask(class, selector)
    })
}

fn own(set: Set, class: Class) -> Id {
    own_value(set, &name_of(class))
}

pub(super) fn whole_in(set: Set, class: Class) -> isize {
    match Kind::of(class) {
        Kind::Number(index) => read(set, index) as isize,
        _ => match own(set, class) {
            0 => usual_of(class).unwrap_or(0),
            number => runtime::send(number, "integerValue", &[]) as isize,
        },
    }
}

pub(super) fn real_in(set: Set, class: Class) -> f64 {
    match Kind::of(class) {
        Kind::Scale => f64::from_bits(set.traits[SCALE] as u64),
        _ => match own(set, class) {
            0 => usual_of(class).unwrap_or(0.0),
            number => crate::apple::shared::asking::ask(number, "doubleValue"),
        },
    }
}

pub(super) fn object_in(set: Set, class: Class) -> Id {
    match Kind::of(class) {
        Kind::Category => category_name(set.traits[CATEGORY]),
        Kind::Language => match own_value(set, LANGUAGE) {
            0 => string::hand_out(""),
            language => language,
        },
        _ => match own(set, class) {
            0 => usual_of(class).unwrap_or(0),
            object => object,
        },
    }
}

pub(super) fn set_with_whole(class: Class, value: isize) -> Set {
    match Kind::of(class) {
        Kind::Number(index) => single(index, value as i64),
        _ => {
            let number = runtime::send(
                runtime::class_named("NSNumber"),
                "numberWithInteger:",
                &[value as usize],
            );
            single_own(&name_of(class), number)
        }
    }
}

pub(super) fn set_with_real(class: Class, value: f64) -> Set {
    if Kind::of(class) == Kind::Scale {
        return single(SCALE, value.to_bits() as i64);
    }
    let numbers = runtime::class_named("NSNumber");
    let selector = runtime::sel("numberWithDouble:");
    let number = runtime::imp_for(numbers, selector).map_or(0, |function| {
        let make: extern "C" fn(Class, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
        make(numbers, selector, value)
    });
    single_own(&name_of(class), number)
}

pub(super) fn set_with_object(class: Class, value: Id) -> Set {
    match Kind::of(class) {
        Kind::Category => single(CATEGORY, category_number(value)),
        Kind::Language => single_own(LANGUAGE, value),
        _ => single_own(&name_of(class), value),
    }
}

/// Whether a set says anything about a trait.
pub(super) fn holds(set: Set, class: Class) -> bool {
    match Kind::of(class) {
        Kind::Number(index) => set.traits[index] != UNSPECIFIED[index],
        Kind::Scale => set.traits[SCALE] != UNSPECIFIED[SCALE],
        Kind::Category => set.traits[CATEGORY] != UNSPECIFIED[CATEGORY],
        Kind::Language => own_value(set, LANGUAGE) != 0,
        Kind::Own => own(set, class) != 0,
    }
}

extern "C" fn with_real(_: Class, _: Sel, value: f64, class: Class) -> Id {
    super::collection::object_of(set_with_real(class, value))
}

extern "C" fn with_whole(_: Class, _: Sel, value: isize, class: Class) -> Id {
    super::collection::object_of(set_with_whole(class, value))
}

extern "C" fn with_object(_: Class, _: Sel, value: Id, class: Class) -> Id {
    super::collection::object_of(set_with_object(class, value))
}

extern "C" fn real_message(this: Id, _: Sel, class: Class) -> f64 {
    real_in(super::collection::set_of(this), class)
}

extern "C" fn whole_message(this: Id, _: Sel, class: Class) -> isize {
    whole_in(super::collection::set_of(this), class)
}

extern "C" fn object_message(this: Id, _: Sel, class: Class) -> Id {
    object_in(super::collection::set_of(this), class)
}

// ----- Comparing two sets -----

pub(super) fn differs(class: Class, old: Set, new: Set) -> bool {
    match Kind::of(class) {
        Kind::Number(index) => old.traits[index] != new.traits[index],
        Kind::Scale => old.traits[SCALE] != new.traits[SCALE],
        Kind::Category => old.traits[CATEGORY] != new.traits[CATEGORY],
        kind => {
            let value = |set| {
                if kind == Kind::Language {
                    own_value(set, LANGUAGE)
                } else {
                    own(set, class)
                }
            };
            let [one, two] = [value(old), value(new)];
            one != two && (one == 0 || two == 0 || runtime::send(one, "isEqual:", &[two]) as u8 == 0)
        }
    }
}

// ----- Lists of traits -----

fn classes(indexes: impl IntoIterator<Item = usize>) -> Vec<Id> {
    let name = |index: usize| match index {
        SCALE => Some("DisplayScale"),
        CATEGORY => Some("PreferredContentSizeCategory"),
        index => NUMBERS.iter().find(|(known, _)| *known == index).map(|(_, name)| *name),
    };
    let names = indexes.into_iter().filter_map(name);
    names
        .map(|name| runtime::class_named(&format!("UITrait{name}")))
        .collect()
}

extern "C" fn for_colors(_: Class, _: Sel) -> Id {
    collections::array_autoreleased(&classes(COLORFUL))
}

extern "C" fn for_pictures(_: Class, _: Sel) -> Id {
    let shape = [IDIOM, SCALE, 2, 3, STYLE, 5, GAMUT, CONTRAST, LEVEL];
    collections::array_autoreleased(&classes(shape))
}

/// The classes of all traits that differ, as a set.
extern "C" fn changed_from(this: Id, _: Sel, other: Id) -> Id {
    let [new, old] = [this, other].map(super::collection::set_of);
    let mut changed = classes((0..COUNT).filter(|&index| new.traits[index] != old.traits[index]));
    for set in [new, old].into_iter().filter(|set| set.own != 0) {
        for key in collections::array_items(runtime::send(set.own, "allKeys", &[])) {
            let name = string::get(key);
            let class = runtime::class_named(if name == LANGUAGE {
                "UITraitTypesettingLanguage"
            } else {
                &name
            });
            if class != 0 && !changed.contains(&class) && differs(class, old, new) {
                changed.push(class);
            }
        }
    }
    let list = collections::array_autoreleased(&changed);
    runtime::send(runtime::class_named("NSSet"), "setWithArray:", &[list])
}
