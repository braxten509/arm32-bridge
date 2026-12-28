//! Lists, maps and numbers a newer game has ready-made in its own file.
//!
//! Since iOS 16 the compiler writes `@[...]`, `@{...}` and `@12` with fixed contents straight into
//! the program, as objects of the `NSConstant...` classes. Their layouts are the compiler's:
//! `{ isa, count, items }`, `{ isa, options, count, keys, values }`, `{ isa, type text, value }`
//! and `{ isa, value }` for the two kinds of fraction.
//!
//! Lists and maps answer the few basic messages here, and everything else in this folder reads
//! them through those, like a game's own class. `super::number` asks `number_words` for numbers.
//!
//! Used by `super::register` and `super::number`. Uses `super::enumerator` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `number_words`, and the lists' and maps' methods.

use std::ffi::c_char;
use std::sync::OnceLock;

use super::{enumerator, isa, keys_equal, number, out_of_range, return_self_copy};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};

/// The whole number, `float` and `double` classes.
static NUMBER_CLASSES: OnceLock<[Class; 3]> = OnceLock::new();

#[repr(C)]
struct List {
    class: Class,
    count: usize,
    items: *const Id,
}

#[repr(C)]
struct Map {
    class: Class,
    options: u64,
    count: usize,
    keys: *const Id,
    values: *const Id,
}

#[repr(C)]
struct Whole {
    class: Class,
    type_text: *const c_char,
    value: u64,
}

pub(super) fn register() {
    let list = define_class("NSConstantArray", "NSArray", size_of::<List>());
    let map = define_class("NSConstantDictionary", "NSDictionary", size_of::<Map>());
    let numbers = [
        "NSConstantIntegerNumber",
        "NSConstantFloatNumber",
        "NSConstantDoubleNumber",
    ];
    let numbers = numbers.map(|name| define_class(name, "NSNumber", size_of::<Whole>()));
    NUMBER_CLASSES.set(numbers).ok();
    methods(
        list,
        &[
            ("count", list_count as usize),
            ("objectAtIndex:", list_item as usize),
            ("copyWithZone:", return_self_copy as usize),
        ],
    );
    methods(
        map,
        &[
            ("count", map_count as usize),
            ("objectForKey:", map_value as usize),
            ("keyEnumerator", map_keys as usize),
            ("copyWithZone:", return_self_copy as usize),
        ],
    );
}

/// Reports whether `object` is a compiler-emitted constant `NSNumber` literal.
#[inline]
pub(super) fn is_constant_number(object: Id) -> bool {
    let class = isa(object);
    NUMBER_CLASSES.get().is_some_and(|classes| classes.contains(&class))
}

/// The two words one of our own numbers would have for the ready-made number at `object`.
/// `None` for every other number.
pub(super) fn number_words(object: Id) -> Option<(usize, u64)> {
    let class = isa(object);
    let place = NUMBER_CLASSES.get()?.iter().position(|&known| known == class)?;
    // SAFETY: the compiler lays out objects of these classes this way.
    unsafe {
        let value = object + size_of::<Class>();
        Some(match place {
            0 => {
                let whole = &*(object as *const Whole);
                (number::whole_word(*whole.type_text as u8), whole.value)
            }
            1 => (number::FLOAT_WORD, f64::from(*(value as *const f32)).to_bits()),
            _ => (number::DOUBLE_WORD, *(value as *const u64)),
        })
    }
}

fn entries<'object>(start: *const Id, count: usize) -> &'object [Id] {
    if start.is_null() {
        return &[];
    }
    // SAFETY: the compiler wrote `count` objects there, which never move or go.
    unsafe { std::slice::from_raw_parts(start, count) }
}

extern "C" fn list_count(this: &List, _: Sel) -> usize {
    this.count
}

extern "C" fn list_item(this: &List, _: Sel, index: usize) -> Id {
    let items = entries(this.items, this.count);
    let item = items.get(index).copied();
    item.unwrap_or_else(|| {
        out_of_range("objectAtIndex:", index, items.len());
        0
    })
}

extern "C" fn map_count(this: &Map, _: Sel) -> usize {
    this.count
}

extern "C" fn map_value(this: &Map, _: Sel, key: Id) -> Id {
    let keys = entries(this.keys, this.count);
    let same = keys.iter().position(|&known| known == key);
    let place = same.or_else(|| keys.iter().position(|&known| keys_equal(known, key)));
    place.map_or(0, |place| entries(this.values, this.count)[place])
}

fn constant_map_next_key(object: Id, cursor: &mut usize) -> Option<Id> {
    // SAFETY: `object` is an `NSConstantDictionary` retained by the enumerator.
    let map = unsafe { &*(object as *const Map) };
    let key = *entries(map.keys, map.count).get(*cursor)?;
    *cursor += 1;
    Some(key)
}

extern "C" fn map_keys(this: &Map, _: Sel) -> Id {
    enumerator::enumerator_for(this as *const Map as Id, 0, constant_map_next_key, |_| 0, false)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::super::{array_items, dictionary_named, number_as_f64, number_as_i64, number_is_float};
    use super::*;
    use crate::apple::core_data::string;
    use crate::apple_objects::runtime;

    /// Catches a wrong place for a part of these objects, whose layout only the compiler decides.
    #[own_test]
    fn ready_made_lists_maps_and_numbers_read_as_the_compiler_wrote_them() {
        crate::loader::run::setup();
        let class = runtime::class_named;
        let address = |thing: *const u64| thing as Id;
        let twelve = [class("NSConstantIntegerNumber"), c"i".as_ptr() as usize, 12];
        let half = [class("NSConstantFloatNumber"), 0.5f32.to_bits() as usize];
        let quarter = [class("NSConstantDoubleNumber"), 0.25f64.to_bits() as usize];
        let values = [&twelve[..], &half[..], &quarter[..]].map(|words| address(words.as_ptr().cast()));
        let list = [class("NSConstantArray"), values.len(), values.as_ptr() as usize];
        let list = address(list.as_ptr().cast());
        assert_eq!(array_items(list), values);
        assert_eq!((number_as_i64(values[0]), number_is_float(values[0])), (12, false));
        assert_eq!((number_as_f64(values[1]), number_as_f64(values[2])), (0.5, 0.25));

        let keys = ["first", "second", "third"].map(string::make);
        let (keys_start, values_start) = (keys.as_ptr() as usize, values.as_ptr() as usize);
        let map = [class("NSConstantDictionary"), 1, keys.len(), keys_start, values_start];
        let map = address(map.as_ptr().cast());
        assert_eq!(dictionary_named(map, "second"), values[1]);
        assert_eq!(dictionary_named(map, "fourth"), 0);
    }
}
