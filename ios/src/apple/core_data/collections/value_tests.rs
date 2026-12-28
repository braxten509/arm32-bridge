//! Unit tests for `NSValue`, `NSNumber`, `NSDecimalNumber`, and nil-terminated variadic makers.
//!
//! Used by `cargo test` via `super::value_tests`. Covers `NSNumber` formatting and `objCType`,
//! `NSDecimalNumber` construction, `NSValue` pointer/bytes/32-bit/geometry boxing, and arm64
//! stack-passed variadic collection initializers.
//!
//! Uses `super::{array, dictionary}` helpers, `crate::apple::core_data::string`,
//! `crate::apple::services::system`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `crate::apple::graphics::geometry`, and `crate::loader::run::setup`.
//!
//! Main parts, in order: variadic arm64 test helper, variadic maker tests, `NSNumber` and
//! `NSDecimalNumber` tests, and `NSValue` pointer/bytes/guest-memory/geometry tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use super::array::{ios_array_init_with_objects_impl, ios_array_with_objects_impl};
use super::dictionary::{init_with_objects_and_keys_address, ios_dict_with_objects_and_keys_impl, pairs};
use super::{array_from, dictionary_from, dictionary_get, number_as_f64, number_as_i64, number_float, number_int};
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, Transform3D};
use crate::apple::services::system::{self, GuestMemory};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

/// Calls `target(first_arg, second_arg, third_arg, ...)` using Apple arm64 stack variadics.
///
/// Places variadic arguments in 8-byte stack slots while pointing `x3`..`x7` at `decoy` so any
/// broken register-reading implementation reads the decoy instead of the stack.
unsafe fn call_apple_variadic(
    target: usize,
    first_arg: usize,
    second_arg: usize,
    third_arg: usize,
    stack: &[usize],
    decoy: &[usize],
) -> usize {
    let mut slots = stack.to_vec();
    slots.resize(stack.len().div_ceil(2) * 2, 0);
    let result: usize;
    std::arch::asm!(
        "mov x20, sp",
        "sub sp, sp, x13",
        "mov x9, #0",
        "2:",
        "cmp x9, x13",
        "b.ge 3f",
        "ldr x10, [x12, x9]",
        "str x10, [sp, x9]",
        "add x9, x9, #8",
        "b 2b",
        "3:",
        "blr x11",
        "mov sp, x20",
        inout("x0") first_arg => result,
        in("x1") second_arg,
        in("x2") third_arg,
        in("x3") decoy.as_ptr(),
        in("x4") decoy.as_ptr(),
        in("x5") decoy.as_ptr(),
        in("x6") decoy.as_ptr(),
        in("x7") decoy.as_ptr(),
        in("x11") target,
        in("x12") slots.as_ptr(),
        in("x13") slots.len() * 8,
        out("x20") _,
        clobber_abi("C"),
    );
    result
}

/// Checks that nil-terminated array and dictionary makers retain each inserted entry once.
#[own_test]
fn nil_terminated_makers_keep_each_entry_once() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let data = runtime::send(
        runtime::send(runtime::class_named("NSMutableData"), "alloc", &[]),
        "initWithLength:",
        &[1],
    );
    ios_array_with_objects_impl(runtime::class_named("NSArray"), 0, data, [0u64].as_ptr());
    assert_eq!(counted::count(data), Some(2), "+[NSArray arrayWithObjects:]");
    ios_array_init_with_objects_impl(
        runtime::alloc_instance(runtime::class_named("NSArray")),
        0,
        data,
        [0u64].as_ptr(),
    );
    assert_eq!(counted::count(data), Some(3), "-[NSArray initWithObjects:]");
    let key = string::make("key");
    ios_dict_with_objects_and_keys_impl(runtime::class_named("NSDictionary"), 0, data, [key as u64, 0].as_ptr());
    assert_eq!(
        counted::count(data),
        Some(4),
        "+[NSDictionary dictionaryWithObjectsAndKeys:]"
    );
}

#[own_test]
fn nil_terminated_initializers_read_the_stack() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let [first, key1, value2, key2, decoy] = ["first", "key1", "second", "key2", "decoy"].map(string::make);
    let dictionary = runtime::alloc_instance(runtime::class_named("NSMutableDictionary"));
    let target = init_with_objects_and_keys_address();
    let result = unsafe {
        call_apple_variadic(
            target,
            dictionary,
            0,
            first,
            &[key1, value2, key2, 0],
            &[decoy, decoy, 0],
        )
    };
    assert_eq!(result, dictionary);
    assert_eq!(
        pairs(dictionary).len(),
        2,
        "read the pairs from the stack, not the registers"
    );
    assert_eq!(dictionary_get(dictionary, key1), first);
    assert_eq!(dictionary_get(dictionary, key2), value2);
}

/// Checks `NSNumber`'s `-stringValue` matches Apple (shortest digits, `nan`, `inf`, u64).
#[own_test]
fn apple_number_text_matches_cfnumber() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let text = |number: Id| string::get(runtime::send(number, "stringValue", &[]));
    assert_eq!(text(number_float(0.1)), "0.1");
    assert_eq!(text(number_float(1e20)), "1e+20");
    assert_eq!(text(number_float(2.5)), "2.5");
    assert_eq!(text(number_float(f64::NAN)), "nan");
    assert_eq!(text(number_float(f64::INFINITY)), "inf");
    assert_eq!(text(number_float(f64::NEG_INFINITY)), "-inf");
    assert_eq!(text(number_int(-42)), "-42");
    let number = runtime::class_named("NSNumber");
    assert_eq!(
        text(runtime::send(
            number,
            "numberWithUnsignedLongLong:",
            &[u64::MAX as usize]
        )),
        "18446744073709551615"
    );
}

/// Checks that `-objCType` reports the C type encoding each `NSNumber` was constructed from.
#[own_test]
fn apple_numbers_report_their_own_type() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let number = runtime::class_named("NSNumber");
    let kind = |value: Id| unsafe { runtime::cstr(runtime::send(value, "objCType", &[])) }.to_string();
    let float: extern "C" fn(Class, Sel, f32) -> Id =
        unsafe { std::mem::transmute(runtime::imp_for(number, runtime::sel("numberWithFloat:")).unwrap()) };
    assert_eq!(kind(float(number, 0, 0.5)), "f");
    assert_eq!(kind(runtime::send(number, "numberWithInt:", &[7])), "i");
    assert_eq!(kind(runtime::send(number, "numberWithBool:", &[1])), "c");
    assert_eq!(kind(runtime::send(number, "numberWithLongLong:", &[7])), "q");
    assert!(
        runtime::responds(number, "numberWithShort:"),
        "numberWithShort: is missing"
    );
    assert_eq!(kind(runtime::send(number, "numberWithShort:", &[7])), "s");
    assert_eq!(kind(number_float(0.5)), "d");
}

/// Checks `NSNumber` unsigned/short accessors and `NSDecimalNumber` mantissa/string/NaN creation.
#[own_test]
fn numbers_and_decimals_keep_their_values() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let number = runtime::class_named("NSNumber");
    let big = runtime::send(number, "numberWithUnsignedLong:", &[u64::MAX as usize]);
    assert_eq!(runtime::send(big, "unsignedLongValue", &[]), u64::MAX as usize);
    let short = runtime::send(number, "numberWithInt:", &[70_000]);
    assert_eq!(
        runtime::send(short, "unsignedShortValue", &[]) & 0xFFFF,
        70_000 & 0xFFFF
    );
    let made = runtime::send(runtime::alloc_instance(number), "initWithUnsignedLongLong:", &[1 << 40]);
    assert_eq!(number_as_i64(made), 1 << 40);
    assert_eq!(unsafe { runtime::cstr(runtime::send(made, "objCType", &[])) }, "q");
    let decimal = runtime::class_named("NSDecimalNumber");
    // 1999 x 10^-2, negative: -19.99
    let price = runtime::send(
        decimal,
        "decimalNumberWithMantissa:exponent:isNegative:",
        &[1999, (-2i16) as u16 as usize, 1],
    );
    assert!((number_as_f64(price) + 19.99).abs() < 1e-9, "{}", number_as_f64(price));
    let whole = runtime::send(decimal, "decimalNumberWithMantissa:exponent:isNegative:", &[25, 3, 0]);
    assert_eq!(number_as_i64(whole), 25_000);
    let parsed = runtime::send(decimal, "decimalNumberWithString:", &[string::make("4.75")]);
    assert_eq!(number_as_f64(parsed), 4.75);
    let nan = runtime::send(decimal, "notANumber", &[]);
    assert!(number_as_f64(nan).is_nan());
    let bad = runtime::send(decimal, "decimalNumberWithString:", &[string::make("price")]);
    assert!(number_as_f64(bad).is_nan(), "text that isn't a number gives NaN");
}

/// Checks `-getObjects:range:`, `-getObjects:andKeys:`, and `NSValue` raw byte boxing.
#[own_test]
fn apple_get_objects_and_bytes_values() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let make_text = string::make;
    let value = runtime::class_named("NSValue");
    for (receiver, name) in [
        (value, "valueWithBytes:objCType:"),
        (value, "value:withObjCType:"),
        (dictionary_from(&[]), "getObjects:andKeys:"),
    ] {
        assert!(runtime::responds(receiver, name), "{name} is missing");
    }
    let list = array_from(&[make_text("a"), make_text("b"), make_text("c")]);
    let mut out = [0 as Id; 2];
    let get: extern "C" fn(Id, Sel, *mut Id, Range) = unsafe {
        std::mem::transmute(runtime::imp_for(list, runtime::sel("getObjects:range:")).expect("getObjects:range:"))
    };
    get(list, 0, out.as_mut_ptr(), Range { location: 1, length: 2 });
    assert_eq!(out.map(string::get), ["b", "c"]);
    let words = dictionary_from(&[(make_text("k1"), make_text("v1")), (make_text("k2"), make_text("v2"))]);
    let (mut values, mut keys) = ([0 as Id; 2], [0 as Id; 2]);
    runtime::send(
        words,
        "getObjects:andKeys:",
        &[values.as_mut_ptr() as usize, keys.as_mut_ptr() as usize],
    );
    // Apple's hash table order: hash("k2") % 3 puts k2 in bucket 1 and k1 in 2.
    assert_eq!(
        (keys.map(string::get), values.map(string::get)),
        (["k2", "k1"].map(String::from), ["v2", "v1"].map(String::from))
    );

    let pair = [7i32, -3i32];
    let kind = c"{pair=ii}";
    let boxed = runtime::send(
        runtime::class_named("NSValue"),
        "valueWithBytes:objCType:",
        &[pair.as_ptr() as usize, kind.as_ptr() as usize],
    );
    assert_eq!(
        unsafe { runtime::cstr(runtime::send(boxed, "objCType", &[])) },
        "{pair=ii}"
    );
    let mut back = [0i32; 2];
    runtime::send(boxed, "getValue:", &[back.as_mut_ptr() as usize]);
    assert_eq!(back, pair);
    let same = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSValue")),
        "initWithBytes:objCType:",
        &[pair.as_ptr() as usize, kind.as_ptr() as usize],
    );
    assert_eq!(runtime::send(same, "isEqualToValue:", &[boxed]) & 0xFF, 1);
    let old = runtime::send(
        runtime::class_named("NSValue"),
        "value:withObjCType:",
        &[pair.as_ptr() as usize, kind.as_ptr() as usize],
    );
    assert_eq!(runtime::send(old, "isEqualToValue:", &[boxed]) & 0xFF, 1);
}

/// Checks `NSValue` pointer and nonretained object boxing, equality, hashing, and `getValue:`.
#[own_test]
fn values_box_pointers() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSValue");
    let boxed = runtime::send(class, "valueWithPointer:", &[0x1234_5670]);
    assert_ne!(boxed, 0, "+[NSValue valueWithPointer:] gave nil");
    assert_eq!(runtime::send(boxed, "pointerValue", &[]), 0x1234_5670);
    let same = runtime::send(class, "valueWithNonretainedObject:", &[0x1234_5670]);
    assert_eq!(runtime::send(same, "nonretainedObjectValue", &[]), 0x1234_5670);
    assert_eq!(runtime::send(boxed, "isEqual:", &[same]) & 0xFF, 1);
    assert_eq!(runtime::send(boxed, "hash", &[]), runtime::send(same, "hash", &[]));
    let other = runtime::send(class, "valueWithPointer:", &[0x99]);
    assert_eq!(runtime::send(boxed, "isEqualToValue:", &[other]) & 0xFF, 0);
    let mut out = 0usize;
    runtime::send(boxed, "getValue:", &[&mut out as *mut usize as usize]);
    assert_eq!(out, 0x1234_5670);
}

/// Checks that `NSValue` reads and writes 4-byte longs/pointers inside 32-bit guest memory.
#[own_test]
fn apple_values_from_32_bit_game_use_its_sizes() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    static GAME: Mutex<[u8; 24]> = Mutex::new([0; 24]);
    let start = GAME.lock().unwrap().as_ptr() as usize;
    static START: AtomicUsize = AtomicUsize::new(0);
    START.store(start, Ordering::Relaxed);
    system::set_guest_memory(GuestMemory {
        owns: |at| (START.load(Ordering::Relaxed)..START.load(Ordering::Relaxed) + 24).contains(&at),
        object_to_host: |guest| guest as Id,
        object_to_guest: |host| host as u32,
    });
    let class = runtime::class_named("NSValue");
    let kind = c"l";
    let mut game = GAME.lock().unwrap();
    game[..8].copy_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88]);
    game[8..].fill(0xee);
    let long = runtime::send(class, "valueWithBytes:objCType:", &[start, kind.as_ptr() as usize]);
    let pointer = runtime::send(class, "valueWithPointer:", &[0x1234_5670]);
    runtime::send(long, "getValue:", &[start + 8]);
    runtime::send(pointer, "getValue:", &[start + 16]);
    assert_eq!(game[8..16], [0x11, 0x22, 0x33, 0x44, 0xee, 0xee, 0xee, 0xee]);
    assert_eq!(game[16..], [0x70, 0x56, 0x34, 0x12, 0xee, 0xee, 0xee, 0xee]);
    // Host memory keeps 8-byte host sizes.
    let mut host = [0xeeu8; 8];
    runtime::send(pointer, "getValue:", &[host.as_mut_ptr() as usize]);
    assert_eq!(usize::from_le_bytes(host), 0x1234_5670);
}

/// Checks `NSValue` boxing and unboxing for `CGPoint`, `CGSize`, `CGRect`, and transforms.
#[own_test]
fn values_box_geometry_structs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let class = runtime::class_named("NSValue");
    let lookup_method = |receiver: Id, name: &str| {
        runtime::imp_for(receiver, runtime::sel(name)).unwrap_or_else(|| panic!("{name} is missing"))
    };
    let meta = |name: &str| lookup_method(class, name);
    let rect = Rect::new(1.5, -2.0, 320.0, 480.25);
    let make_rect: extern "C" fn(Class, Sel, Rect) -> Id = unsafe { std::mem::transmute(meta("valueWithCGRect:")) };
    let boxed = make_rect(class, runtime::sel("valueWithCGRect:"), rect);
    let get_rect: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(lookup_method(boxed, "CGRectValue")) };
    assert_eq!(get_rect(boxed, 0), rect);
    let kind = runtime::send(boxed, "objCType", &[]);
    assert_eq!(unsafe { runtime::cstr(kind) }, "{CGRect={CGPoint=dd}{CGSize=dd}}");
    let again = make_rect(class, 0, rect);
    assert_eq!(runtime::send(boxed, "isEqualToValue:", &[again]) & 0xFF, 1);
    assert_eq!(
        runtime::send(boxed, "isEqual:", &[make_rect(class, 0, Rect::default())]) & 0xFF,
        0
    );

    let make_point: extern "C" fn(Class, Sel, Point) -> Id = unsafe { std::mem::transmute(meta("valueWithCGPoint:")) };
    let point = make_point(class, 0, Point { x: 3.0, y: 4.0 });
    let get_point: extern "C" fn(Id, Sel) -> Point =
        unsafe { std::mem::transmute(lookup_method(point, "CGPointValue")) };
    assert_eq!(get_point(point, 0), Point { x: 3.0, y: 4.0 });
    let make_size: extern "C" fn(Class, Sel, Size) -> Id = unsafe { std::mem::transmute(meta("valueWithCGSize:")) };
    let size = make_size(
        class,
        0,
        Size {
            width: 5.0,
            height: 6.0,
        },
    );
    let get_size: extern "C" fn(Id, Sel) -> Size = unsafe { std::mem::transmute(lookup_method(size, "CGSizeValue")) };
    assert_eq!(
        get_size(size, 0),
        Size {
            width: 5.0,
            height: 6.0,
        }
    );
    let turn = Transform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        tx: 7.0,
        ty: 8.0,
    };
    let make_transform: extern "C" fn(Class, Sel, Transform) -> Id =
        unsafe { std::mem::transmute(meta("valueWithCGAffineTransform:")) };
    let transform = make_transform(class, 0, turn);
    let get_transform: extern "C" fn(Id, Sel) -> Transform =
        unsafe { std::mem::transmute(lookup_method(transform, "CGAffineTransformValue")) };
    assert_eq!(get_transform(transform, 0), turn);
    let mut cells = [0.0f64; 16];
    cells
        .iter_mut()
        .enumerate()
        .for_each(|(i, cell)| *cell = i as f64 + 0.5);
    let make_transform_3d: extern "C" fn(Class, Sel, Transform3D) -> Id =
        unsafe { std::mem::transmute(meta("valueWithCATransform3D:")) };
    let three = make_transform_3d(class, 0, Transform3D(cells));
    let get_transform_3d: extern "C" fn(Id, Sel) -> Transform3D =
        unsafe { std::mem::transmute(lookup_method(three, "CATransform3DValue")) };
    assert_eq!(get_transform_3d(three, 0).0, cells);
    // `getValue:` copies the struct's bytes.
    let mut out = Point::default();
    runtime::send(point, "getValue:", &[&mut out as *mut Point as usize]);
    assert_eq!(out, Point { x: 3.0, y: 4.0 });
}
