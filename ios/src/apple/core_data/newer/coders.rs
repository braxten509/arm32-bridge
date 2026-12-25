//! What keyed archives read and write besides plain objects: places, sizes and lists of a class.
//!
//! Used by `super::register`. A place is kept as its text (`{1, 2}`), as Apple's archives do. Uses
//! `core_data::{collections, string}`, `graphics::geometry`, `shared::object` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, writing, reading, and lists of one class.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Nothing;
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSCoderReadCorruptError`.
const NOT_READABLE: isize = 4864;

const ANSWERS: &[Described] = &[Described {
    name: "NSKeyedUnarchiver",
    of_object: &[
        ("error", Nothing),
        ("failWithError:", Nothing),
        ("allowedClasses", Nothing),
    ],
    ..BARE
}];

pub(super) fn register() {
    extend(ANSWERS);
    methods(
        runtime::class_named("NSKeyedArchiver"),
        &[
            ("encodeCGPoint:forKey:", encode_point as usize),
            ("encodeCGVector:forKey:", encode_point as usize),
            ("encodeCGSize:forKey:", encode_size as usize),
            ("encodeCGRect:forKey:", encode_rect as usize),
            ("encodeCGAffineTransform:forKey:", encode_transform as usize),
            ("encodeUIEdgeInsets:forKey:", encode_edges as usize),
            ("encodeUIOffset:forKey:", encode_point as usize),
        ],
    );
    let reader = runtime::class_named("NSKeyedUnarchiver");
    methods(
        reader,
        &[
            ("decodeCGVectorForKey:", decode_point as usize),
            ("decodeUIOffsetForKey:", decode_point as usize),
            ("decodeCGAffineTransformForKey:", decode_transform as usize),
            ("decodeUIEdgeInsetsForKey:", decode_edges as usize),
            ("decodeArrayOfObjectsOfClass:forKey:", decode_list as usize),
            ("decodeArrayOfObjectsOfClasses:forKey:", decode_list as usize),
            (
                "decodeDictionaryWithKeysOfClass:objectsOfClass:forKey:",
                decode_table as usize,
            ),
            (
                "decodeDictionaryWithKeysOfClasses:objectsOfClasses:forKey:",
                decode_table as usize,
            ),
            ("decodePropertyListForKey:", decode_object as usize),
            ("decodeValueOfObjCType:at:size:", decode_sized as usize),
        ],
    );
    class_methods(
        reader,
        &[
            ("unarchivedArrayOfObjectsOfClass:fromData:error:", list_from as usize),
            ("unarchivedArrayOfObjectsOfClasses:fromData:error:", list_from as usize),
            (
                "unarchivedDictionaryWithKeysOfClass:objectsOfClass:fromData:error:",
                table_from as usize,
            ),
            (
                "unarchivedDictionaryWithKeysOfClasses:objectsOfClasses:fromData:error:",
                table_from as usize,
            ),
        ],
    );
}

// ----- Writing -----

/// `{1, 2}` for two numbers, `{{1, 2}, {3, 4}}` for a rectangle, as `NSStringFromCGPoint` and its kin write.
fn write(this: Id, text: &str, key: Id) {
    let text = counted::autorelease(string::make(text));
    runtime::send(this, "encodeObject:forKey:", &[text, key]);
}

fn row(numbers: &[f64]) -> String {
    let parts: Vec<String> = numbers.iter().map(|number| format!("{number}")).collect();
    format!("{{{}}}", parts.join(", "))
}

extern "C" fn encode_point(this: Id, _: Sel, point: Point, key: Id) {
    write(this, &row(&[point.x, point.y]), key);
}

extern "C" fn encode_size(this: Id, _: Sel, size: Size, key: Id) {
    write(this, &row(&[size.width, size.height]), key);
}

extern "C" fn encode_rect(this: Id, _: Sel, rect: Rect, key: Id) {
    let (origin, size) = (
        row(&[rect.origin.x, rect.origin.y]),
        row(&[rect.size.width, rect.size.height]),
    );
    write(this, &format!("{{{origin}, {size}}}"), key);
}

/// Six numbers are more than the registers for one structure hold: the caller hands over a copy's address.
extern "C" fn encode_transform(this: Id, _: Sel, transform: Transform, key: Id) {
    let Transform { a, b, c, d, tx, ty } = transform;
    write(this, &row(&[a, b, c, d, tx, ty]), key);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Edges([f64; 4]);

extern "C" fn encode_edges(this: Id, _: Sel, edges: Edges, key: Id) {
    write(this, &row(&edges.0), key);
}

// ----- Reading -----

/// The numbers of a text such as `{1, 2}`; what is missing is 0.
fn read<const COUNT: usize>(this: Id, key: Id) -> [f64; COUNT] {
    let text = match runtime::send(this, "decodeObjectForKey:", &[key]) {
        0 => String::new(),
        text => string::get(text),
    };
    let mut numbers = [0.0; COUNT];
    let found = text
        .split(|letter: char| "{}, ".contains(letter))
        .filter_map(|part| part.parse::<f64>().ok());
    for (place, number) in numbers.iter_mut().zip(found) {
        *place = number;
    }
    numbers
}

extern "C" fn decode_point(this: Id, _: Sel, key: Id) -> Point {
    let [x, y] = read(this, key);
    Point { x, y }
}

extern "C" fn decode_transform(this: Id, _: Sel, key: Id) -> Transform {
    let [a, b, c, d, tx, ty] = read(this, key);
    Transform { a, b, c, d, tx, ty }
}

extern "C" fn decode_edges(this: Id, _: Sel, key: Id) -> Edges {
    Edges(read(this, key))
}

extern "C" fn decode_object(this: Id, _: Sel, key: Id) -> Id {
    runtime::send(this, "decodeObjectForKey:", &[key])
}

extern "C" fn decode_sized(this: Id, _: Sel, kind: usize, at: usize, _size: usize) {
    runtime::send(this, "decodeValueOfObjCType:at:", &[kind, at]);
}

// ----- Lists of one class -----

/// `wanted` is a class, a set of classes, or 0 for any.
fn all_are(list: &[Id], wanted: Id) -> bool {
    let classes: Vec<Class> = if wanted == 0 {
        return true;
    } else if runtime::responds(wanted, "allObjects") {
        collections::array_items(runtime::send(wanted, "allObjects", &[]))
    } else {
        vec![wanted]
    };
    list.iter()
        .all(|&item| classes.iter().any(|&class| runtime::is_kind_of(item, class)))
}

/// `list` when it is an array of the wanted class only.
fn checked_list(list: Id, class: Id) -> Id {
    let right = list != 0
        && runtime::is_kind_of(list, runtime::class_named("NSArray"))
        && all_are(&collections::array_items(list), class);
    if right {
        list
    } else {
        0
    }
}

fn checked_table(table: Id, keys: Id, objects: Id) -> Id {
    if table == 0 || !runtime::is_kind_of(table, runtime::class_named("NSDictionary")) {
        return 0;
    }
    let part = |name: &str| collections::array_items(runtime::send(table, name, &[]));
    if all_are(&part("allKeys"), keys) && all_are(&part("allValues"), objects) {
        table
    } else {
        0
    }
}

extern "C" fn decode_list(this: Id, _: Sel, class: Id, key: Id) -> Id {
    checked_list(runtime::send(this, "decodeObjectForKey:", &[key]), class)
}

extern "C" fn decode_table(this: Id, _: Sel, keys: Id, objects: Id, key: Id) -> Id {
    checked_table(runtime::send(this, "decodeObjectForKey:", &[key]), keys, objects)
}

fn root(class: Class, data: Id, error: *mut Id) -> Id {
    runtime::send(class, "unarchiveTopLevelObjectWithData:error:", &[data, error as usize])
}

/// Tells that an archive holds something else than what was asked for.
fn said_why(found: Id, wanted: Id, error: *mut Id) -> Id {
    if found != 0 && wanted == 0 && !error.is_null() {
        let text = "The data couldn't be read because it isn't in the correct format.";
        unsafe { *error = counted::autorelease(extras::error("NSCocoaErrorDomain", NOT_READABLE, text)) };
    }
    wanted
}

extern "C" fn list_from(class: Class, _: Sel, items: Id, data: Id, error: *mut Id) -> Id {
    let found = root(class, data, error);
    let list = checked_list(found, items);
    said_why(found, list, error)
}

extern "C" fn table_from(class: Class, _: Sel, keys: Id, objects: Id, data: Id, error: *mut Id) -> Id {
    let found = root(class, data, error);
    let table = checked_table(found, keys, objects);
    said_why(found, table, error)
}
