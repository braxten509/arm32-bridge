//! Unit tests for `NSKeyedArchiver` and `NSKeyedUnarchiver` round-trips, cycles, and `NSCoding`.
//!
//! Used by `cargo test` via `super::archive_tests`. Uses `super::{archiver, unarchiver, MAX_DEPTH}`,
//! `super::super::extras`, `crate::apple::shared::{object, properties}`,
//! `crate::apple_objects::runtime`, `crate::fw::{collections, data, geometry, plist, string}`,
//! and `crate::loader::run`.
//!
//! Main parts, in order: test constants and helpers, plain/boxed/cycle archive tests, custom
//! `CoderTestHero` fixture, and custom-class archive tests.

use std::sync::{Once, OnceLock};

use super::super::extras;
use super::archiver::archive;
use super::unarchiver::{unarchive, unarchive_quietly};
use super::MAX_DEPTH;
use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Transform};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::run;

/// A binary keyed archive as Apple writes it: `{"score": 42, "names": ["Siris"]}`.
const APPLE_ARCHIVE: &str = "62706c6973743030d4010203040506070a59246172636869766572582476657273696f6e5424746f7058246f626a656374735f100f4e534b65796564417263686976657212000186a0d1080954726f6f748001a90b0c1718191a1e1f2555246e756c6cd30d0e0f101316574e532e6b6579735a4e532e6f626a656374735624636c617373a2111280028003a214158004800580075573636f7265556e616d6573102ad20e0f1b1da11c80068008555369726973d2202122235a24636c6173736e616d655824636c61737365735c4e5344696374696f6e617279a22224584e534f626a656374d220212627574e534172726179a2262408111b24293244494c51535d636a727d8487898b8e9092949aa0a2a7a9abadb3b8c3ccd9dce5eaf200000000000001010000000000000028000000000000000000000000000000f5";

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Spot {
    x: f32,
    y: f32,
}

fn ready() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[own_test]
fn apple_keyed_archive_reads_as_its_objects() {
    ready();
    let root = unarchive(&plist::parse(&hex(APPLE_ARCHIVE)).unwrap()).unwrap();
    assert!(collections::is_dictionary(root));
    assert_eq!(
        collections::number_as_i64(collections::dictionary_get(root, string::make("score"))),
        42
    );
    let names = collections::array_items(collections::dictionary_get(root, string::make("names")));
    assert_eq!(names.len(), 1);
    assert_eq!(string::get(names[0]), "Siris");
}

#[own_test]
fn keyed_archive_round_trip() {
    ready();
    let list = collections::array_from(&[
        string::make("a"),
        collections::number_int(7),
        collections::number_bool(true),
        collections::number_float(1.5),
    ]);
    let object = collections::dictionary_from(&[
        (string::make("list"), list),
        (string::make("blob"), data::make(b"xyz")),
        (string::make("when"), extras::date(12345.5)),
    ]);
    let text = plist::to_xml(&archive(object).unwrap());
    assert!(text.contains("NSKeyedArchiver") && text.contains("CF$UID"));
    let back = unarchive(&plist::parse(text.as_bytes()).unwrap()).unwrap();
    let items = collections::array_items(collections::dictionary_get(back, string::make("list")));
    assert_eq!(string::get(items[0]), "a");
    assert_eq!(collections::number_as_i64(items[1]), 7);
    assert!(collections::number_is_bool(items[2]));
    assert_eq!(collections::number_as_f64(items[3]), 1.5);
    assert_eq!(
        data::bytes(collections::dictionary_get(back, string::make("blob"))),
        b"xyz"
    );
    assert_eq!(
        extras::date_value(collections::dictionary_get(back, string::make("when"))),
        12345.5
    );
}

/// Verifies boxed geometry values archive in Foundation's text format and decode back equally.
#[own_test]
fn keyed_archives_keep_boxed_values() {
    ready();
    let point = collections::value_with(collections::POINT_TYPE, &Point { x: 1.5, y: -2.0 });
    let rect = collections::value_with(collections::RECT_TYPE, &Rect::new(0.1, 2.0, 30.0, 40.0));
    let range = collections::value_with(collections::RANGE_TYPE, &string::Range { location: 3, length: 9 });
    let turn = Transform {
        a: 0.0,
        b: 1.0,
        c: -1.0,
        d: 0.0,
        tx: 7.0,
        ty: 8.0,
    };
    let transform = collections::value_with(collections::TRANSFORM_TYPE, &turn);
    let object = collections::array_from(&[point, rect, range, transform]);
    let text = plist::to_xml(&archive(object).expect("boxed values save"));
    assert!(
        text.contains("<key>NS.pointval</key>") && text.contains("{1.5, -2}"),
        "{text}"
    );
    let back = collections::array_items(unarchive(&plist::parse(text.as_bytes()).unwrap()).unwrap());
    assert_eq!(back.len(), 4);
    for (before, after) in [point, rect, range, transform].into_iter().zip(back) {
        assert_eq!(
            runtime::send(before, "isEqualToValue:", &[after]) & 0xFF,
            1,
            "{} came back as {}",
            string::describe(before),
            string::describe(after)
        );
    }
}

#[own_test]
fn plain_property_lists_are_not_archives() {
    ready();
    let value = Value::Dict(vec![("score".into(), Value::Integer(1))]);
    assert!(unarchive(&value).is_none());
}

/// Verifies container cycles round-trip intact while nesting past `MAX_DEPTH` fails cleanly.
#[own_test]
fn keyed_archives_with_container_loops_and_deep_nesting() {
    ready();
    let list = runtime::send(
        runtime::send(runtime::class_named("NSMutableArray"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(list, "addObject:", &[string::make("x")]);
    runtime::send(list, "addObject:", &[list]);
    let back = unarchive(&archive(list).expect("a looped array is written")).expect("and read");
    let items = collections::array_items(back);
    assert_eq!(string::get(items[0]), "x");
    assert_eq!(items[1], back, "the array holds itself again");

    let mut deep = string::make("bottom");
    for _ in 0..MAX_DEPTH {
        deep = collections::array_from(&[deep]);
    }
    let back = unarchive(&archive(deep).expect("nesting up to the limit is written")).expect("and read back");
    let bottom = (0..MAX_DEPTH).fold(back, |list, _| collections::array_items(list)[0]);
    assert_eq!(string::get(bottom), "bottom");
    for _ in 0..10 {
        deep = collections::array_from(&[deep]);
    }
    assert!(archive(deep).is_none(), "nesting past the limit isn't written");
    // The same depth written by hand: read as nothing, not a crash.
    let class = Value::Dict(vec![
        (
            "$classes".into(),
            Value::Array(vec![Value::String("NSArray".into()), Value::String("NSObject".into())]),
        ),
        ("$classname".into(), Value::String("NSArray".into())),
    ]);
    let mut objects = vec![Value::String("$null".into()), class, Value::String("bottom".into())];
    for _ in 0..MAX_DEPTH + 10 {
        let inner = objects.len() as u64 - 1;
        objects.push(Value::Dict(vec![
            ("NS.objects".into(), Value::Array(vec![Value::Uid(inner)])),
            ("$class".into(), Value::Uid(1)),
        ]));
    }
    let root = objects.len() as u64 - 1;
    let hand_archive = Value::Dict(vec![
        ("$archiver".into(), Value::String("NSKeyedArchiver".into())),
        ("$objects".into(), Value::Array(objects)),
        ("$top".into(), Value::Dict(vec![("root".into(), Value::Uid(root))])),
        ("$version".into(), Value::Integer(100_000)),
    ]);
    assert!(unarchive_quietly(&hand_archive).is_none());
}

fn implementation_of(object: Id, name: &str) -> usize {
    runtime::imp_for(object, runtime::sel(name)).unwrap_or_else(|| panic!("{name} is missing"))
}

extern "C" fn hero_encode(this: Id, _: Sel, coder: Id) {
    let key = string::make;
    let field = |name: &'static str| property_get(this, name).unwrap_or(0);
    runtime::send(coder, "encodeObject:forKey:", &[field("name") as Id, key("name")]);
    runtime::send(coder, "encodeObject:forKey:", &[field("pet") as Id, key("pet")]);
    runtime::send(coder, "encodeInt:forKey:", &[field("level") as usize, key("level")]);
    runtime::send(coder, "encodeInteger:forKey:", &[field("gold") as usize, key("gold")]);
    runtime::send(coder, "encodeInt64:forKey:", &[field("xp") as usize, key("xp")]);
    runtime::send(coder, "encodeBool:forKey:", &[field("alive") as usize, key("alive")]);
    let double: extern "C" fn(Id, Sel, f64, Id) =
        unsafe { std::mem::transmute(implementation_of(coder, "encodeDouble:forKey:")) };
    double(coder, 0, f64::from_bits(field("speed")), key("speed"));
    let float: extern "C" fn(Id, Sel, f32, Id) =
        unsafe { std::mem::transmute(implementation_of(coder, "encodeFloat:forKey:")) };
    float(coder, 0, f64::from_bits(field("luck")) as f32, key("luck"));
    let spot = Spot { x: 1.5, y: -2.0 };
    let kind = c"{Spot=ff}";
    runtime::send(
        coder,
        "encodeValueOfObjCType:at:",
        &[kind.as_ptr() as usize, &spot as *const Spot as usize],
    );
}

extern "C" fn hero_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let key = string::make;
    let object = |name: &str| runtime::send(coder, "decodeObjectForKey:", &[key(name)]);
    property_set(this, "name", object("name") as u64);
    property_set(this, "pet", object("pet") as u64);
    property_set(
        this,
        "level",
        runtime::send(coder, "decodeIntForKey:", &[key("level")]) as u32 as i32 as i64 as u64,
    );
    property_set(
        this,
        "gold",
        runtime::send(coder, "decodeIntegerForKey:", &[key("gold")]) as u64,
    );
    property_set(
        this,
        "xp",
        runtime::send(coder, "decodeInt64ForKey:", &[key("xp")]) as u64,
    );
    property_set(
        this,
        "alive",
        (runtime::send(coder, "decodeBoolForKey:", &[key("alive")]) & 0xFF) as u64,
    );
    let double: extern "C" fn(Id, Sel, Id) -> f64 =
        unsafe { std::mem::transmute(implementation_of(coder, "decodeDoubleForKey:")) };
    property_set(this, "speed", double(coder, 0, key("speed")).to_bits());
    let float: extern "C" fn(Id, Sel, Id) -> f32 =
        unsafe { std::mem::transmute(implementation_of(coder, "decodeFloatForKey:")) };
    property_set(this, "luck", (float(coder, 0, key("luck")) as f64).to_bits());
    let mut spot = Spot::default();
    let kind = c"{Spot=ff}";
    runtime::send(
        coder,
        "decodeValueOfObjCType:at:",
        &[kind.as_ptr() as usize, &mut spot as *mut Spot as usize],
    );
    property_set(this, "spotX", (spot.x as f64).to_bits());
    property_set(this, "spotY", (spot.y as f64).to_bits());
    this
}

fn hero_class() -> Class {
    static CLASS: OnceLock<Class> = OnceLock::new();
    *CLASS.get_or_init(|| {
        let class = define_class("CoderTestHero", "NSObject", 8);
        methods(
            class,
            &[
                ("encodeWithCoder:", hero_encode as usize),
                ("initWithCoder:", hero_init_with_coder as usize),
            ],
        );
        class
    })
}

fn hero(name: &str, level: i32) -> Id {
    let object = runtime::alloc_instance(hero_class());
    property_set(object, "name", string::make(name) as u64);
    property_set(object, "level", level as i64 as u64);
    property_set(object, "gold", (-5i64) as u64);
    property_set(object, "xp", (1u64 << 40) + 3);
    property_set(object, "alive", 1);
    property_set(object, "speed", 2.25f64.to_bits());
    property_set(object, "luck", 0.75f64.to_bits());
    object
}

/// Verifies custom `NSCoding` objects round-trip all scalar, struct, and cyclic object fields.
#[own_test]
fn keyed_coders_save_and_read_game_objects() {
    ready();
    let (siris, drake) = (hero("Siris", -7), hero("Drake", 3));
    property_set(siris, "pet", drake as u64);
    property_set(drake, "pet", siris as u64);
    let archive_data = runtime::send(
        runtime::class_named("NSKeyedArchiver"),
        "archivedDataWithRootObject:",
        &[siris],
    );
    assert_ne!(archive_data, 0, "the archiver refused a game object");
    let text = format!("{:?}", plist::parse(&data::bytes(archive_data)).unwrap());
    assert!(
        text.contains("CoderTestHero") && text.contains("NSKeyedArchiver"),
        "{text}"
    );
    let back = runtime::send(
        runtime::class_named("NSKeyedUnarchiver"),
        "unarchiveObjectWithData:",
        &[archive_data],
    );
    assert_ne!(back, 0, "the unarchiver read nothing");
    let field = |object: Id, name: &'static str| property_get(object, name).unwrap_or(0);
    assert_eq!(string::get(field(back, "name") as Id), "Siris");
    assert_eq!(field(back, "level") as i64, -7);
    assert_eq!(field(back, "gold") as i64, -5);
    assert_eq!(field(back, "xp"), (1u64 << 40) + 3);
    assert_eq!(field(back, "alive"), 1);
    assert_eq!(f64::from_bits(field(back, "speed")), 2.25);
    assert_eq!(f64::from_bits(field(back, "luck")), 0.75);
    assert_eq!(
        (
            f64::from_bits(field(back, "spotX")),
            f64::from_bits(field(back, "spotY"))
        ),
        (1.5, -2.0)
    );
    let pet = field(back, "pet") as Id;
    assert_eq!(string::get(field(pet, "name") as Id), "Drake");
    assert_eq!(field(pet, "pet") as Id, back, "the loop comes back as the same object");

    // The long way: a coder writing into a mutable data, keys at the top level.
    let bytes = runtime::send(runtime::class_named("NSMutableData"), "data", &[]);
    let writer = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSKeyedArchiver")),
        "initForWritingWithMutableData:",
        &[bytes],
    );
    runtime::send(
        writer,
        "encodeObject:forKey:",
        &[collections::array_from(&[drake]), string::make("party")],
    );
    runtime::send(writer, "encodeInt:forKey:", &[42, string::make("turn")]);
    runtime::send(writer, "finishEncoding", &[]);
    assert!(!data::bytes(bytes).is_empty(), "finishEncoding wrote nothing");
    let reader = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSKeyedUnarchiver")),
        "initForReadingWithData:",
        &[bytes],
    );
    assert_eq!(
        runtime::send(reader, "decodeIntForKey:", &[string::make("turn")]) as i32,
        42
    );
    assert_eq!(
        runtime::send(reader, "containsValueForKey:", &[string::make("nope")]) & 0xFF,
        0
    );
    let party = collections::array_items(runtime::send(reader, "decodeObjectForKey:", &[string::make("party")]));
    assert_eq!(string::get(field(party[0], "name") as Id), "Drake");
    runtime::send(reader, "finishDecoding", &[]);
}

extern "C" fn public_face(_this: Id, _: Sel) -> Class {
    hero_class()
}

/// Verifies archives store the class named by `-classForKeyedArchiver` / `-classForCoder`.
#[own_test]
fn apple_archives_name_the_class_for_keyed_archiver() {
    ready();
    let _ = hero_class();
    let member = define_class("CoderTestHeroMember", "CoderTestHero", 8);
    methods(member, &[("classForCoder", public_face as usize)]);
    let object = runtime::alloc_instance(member);
    property_set(object, "name", string::make("Member") as u64);
    let archive_data = runtime::send(
        runtime::class_named("NSKeyedArchiver"),
        "archivedDataWithRootObject:",
        &[object],
    );
    let text = format!("{:?}", plist::parse(&data::bytes(archive_data)).unwrap());
    assert!(
        text.contains("CoderTestHero") && !text.contains("CoderTestHeroMember"),
        "{text}"
    );
    let back = runtime::send(
        runtime::class_named("NSKeyedUnarchiver"),
        "unarchiveObjectWithData:",
        &[archive_data],
    );
    let class = runtime::lock().class_of(back);
    assert_eq!(class, hero_class());
}
