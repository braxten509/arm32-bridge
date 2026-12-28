//! Tests for UIProgressView floats, array sort callbacks, dictionary arrays, and file handles.
//!
//! Run by `cargo test` inside `objects::bridge`. Uses `super::test_support`, `super::*`,
//! `crate::apple::core_data::{collections, data, progress, string}`,
//! `crate::apple_objects::runtime`, and `crate::loader::run`.
//!
//! Main parts, in order: `UIProgressView` float test, array sorting with a guest comparator,
//! `NSDictionary -getObjects:andKeys:` array filling, and `NSFileHandle` selector-row tests.

use std::sync::{Mutex, Once};

use guest32_image::ObjcMetadata32;

use crate::apple::core_data::{collections, data, progress, string as apple_string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::run;

use super::super::testing::Fake;
use super::test_support::send;
use super::{install, Bridge};

/// `UIProgressView`'s progress is a C float: a 32-bit game's `setProgress:`
/// (and `setProgress:animated:`) reach it with the value it sent.
#[own_test]
fn progress_bars_get_their_float_progress_from_32_bit_games() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let bar = runtime::send(
        runtime::send(runtime::class_named("UIProgressView"), "alloc", &[]),
        "init",
        &[],
    );
    let fake = Fake::new();
    let bridge = Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap());
    let proxy = bridge.lock().unwrap().guest_object(fake, bar).unwrap();
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    send(&bridge, fake, &[proxy, selector("setProgress:"), 0.5f32.to_bits()]).unwrap();
    assert_eq!(progress::progress(bar), 0.5);
    send(
        &bridge,
        fake,
        &[proxy, selector("setProgress:animated:"), 0.25f32.to_bits(), 1],
    )
    .unwrap();
    assert_eq!(progress::progress(bar), 0.25);
    let back = send(&bridge, fake, &[proxy, selector("progress")]).unwrap() as u32;
    assert_eq!(f32::from_bits(back), 0.25, "read back as a float");
}

/// `-sortUsingFunction:context:` / `-sortedArrayUsingFunction:context:` from a
/// 32-bit game: the comparator is game code, called with the elements' guest
/// ids and the game's context.
#[own_test]
fn framework_arrays_sort_with_game_function() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let numbers = |values: &[usize]| {
        let list = runtime::send(runtime::class_named("NSMutableArray"), "new", &[]);
        for &number in values {
            runtime::send(
                list,
                "addObject:",
                &[runtime::send(
                    runtime::class_named("NSNumber"),
                    "numberWithInt:",
                    &[number],
                )],
            );
        }
        list
    };
    let values = |list: Id| -> Vec<i64> {
        let count = runtime::send(list, "count", &[]);
        (0..count)
            .map(|i| collections::number_as_f64(runtime::send(list, "objectAtIndex:", &[i])) as i64)
            .collect()
    };
    let contexts: &'static Mutex<Vec<u32>> = Box::leak(Box::new(Mutex::new(Vec::new())));
    // Largest first: `NSOrderedAscending` (-1) when the first is larger.
    fake.code(0x4201, move |words| {
        contexts.lock().unwrap().push(words[2]);
        let value = |guest_object: u32| {
            collections::number_as_f64(bridge.lock().unwrap().host_object_for(fake, guest_object).unwrap())
        };
        let (left, right) = (value(words[0]), value(words[1]));
        (if left > right {
            -1i32
        } else if left < right {
            1
        } else {
            0
        }) as u32 as u64
    });
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);
    let list = numbers(&[3, 1, 4, 1, 5]);
    let proxy = bridge.lock().unwrap().guest_object(fake, list).unwrap();
    send(
        bridge,
        fake,
        &[proxy, selector("sortUsingFunction:context:"), 0x4201, 77],
    )
    .unwrap();
    assert_eq!(values(list), [5, 4, 3, 1, 1]);
    let other = numbers(&[2, 9, 7]);
    let proxy = bridge.lock().unwrap().guest_object(fake, other).unwrap();
    let sorted = send(
        bridge,
        fake,
        &[proxy, selector("sortedArrayUsingFunction:context:"), 0x4201, 77],
    )
    .unwrap() as u32;
    assert_eq!(
        values(bridge.lock().unwrap().host_object_for(fake, sorted).unwrap()),
        [9, 7, 2]
    );
    assert_eq!(values(other), [2, 9, 7], "the receiver stays as it was");
    let contexts = contexts.lock().unwrap();
    assert!(
        !contexts.is_empty() && contexts.iter().all(|&entry| entry == 77),
        "{contexts:?}"
    );
}

/// `-getObjects:andKeys:` from a 32-bit game: both arrays come back whole (as
/// many guest ids as the dictionary holds), either may be NULL.
#[own_test]
fn apple_dictionary_get_objects_and_keys_fills_whole_guest_arrays() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    let bridge: &'static Mutex<Bridge> =
        Box::leak(Box::new(Mutex::new(Bridge::new(&ObjcMetadata32::default()).unwrap())));
    let dictionary = runtime::send(runtime::class_named("NSMutableDictionary"), "new", &[]);
    for (key, value) in [("a", 1), ("b", 2), ("c", 3)] {
        let number = runtime::send(runtime::class_named("NSNumber"), "numberWithInt:", &[value]);
        runtime::send(dictionary, "setObject:forKey:", &[number, apple_string::make(key)]);
    }
    let selector = bridge.lock().unwrap().guest_selector(fake, "getObjects:andKeys:");
    let proxy = bridge.lock().unwrap().guest_object(fake, dictionary).unwrap();
    let (objects, keys) = (fake.words(&[0xeeee; 3]), fake.words(&[0xeeee; 3]));
    send(bridge, fake, &[proxy, selector, objects, keys]).unwrap();
    let host = |guest_object: u32| bridge.lock().unwrap().host_object_for(fake, guest_object).unwrap();
    let mut pairs: Vec<(String, i64)> = (0..3)
        .map(|i| {
            (
                apple_string::get(host(fake.u32_at(keys + i * 4))),
                collections::number_as_f64(host(fake.u32_at(objects + i * 4))) as i64,
            )
        })
        .collect();
    pairs.sort();
    assert_eq!(
        pairs,
        [("a".to_string(), 1), ("b".to_string(), 2), ("c".to_string(), 3)]
    );
    let only_keys = fake.words(&[0xeeee; 3]);
    send(bridge, fake, &[proxy, selector, 0, only_keys]).unwrap();
    assert!(
        (0..3).all(|i| fake.u32_at(only_keys + i * 4) != 0xeeee),
        "keys alone are filled too"
    );
}

/// `NSFileHandle`'s methods have rows in `framework_selectors.tsv`: a 32-bit game
/// reaches them with their real types (a missing row is "no type encoding").
#[own_test]
fn guest_file_handles_reach_the_host_with_their_types() {
    static ONCE: Once = Once::new();
    ONCE.call_once(run::setup);
    let fake = Fake::new();
    // No game classes: this is about a framework class's selector rows only.
    let metadata = ObjcMetadata32::default();
    let bridge: &'static Mutex<Bridge> = Box::leak(Box::new(Mutex::new(Bridge::new(&metadata).unwrap())));
    install(bridge, fake, &metadata).unwrap();
    let (file_class, _) = bridge.lock().unwrap().framework_class(fake, "NSFileHandle");
    let selector = |name: &str| bridge.lock().unwrap().guest_selector(fake, name);

    let folder = std::env::temp_dir().join(format!("gamebridge-guest-file-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("guest.txt");
    std::fs::write(&path, b"hello world").unwrap();
    let host_path = apple_string::make(&path.to_string_lossy());
    let guest_path = bridge.lock().unwrap().guest_object(fake, host_path).unwrap();

    let handle = send(
        bridge,
        fake,
        &[file_class, selector("fileHandleForReadingAtPath:"), guest_path],
    )
    .unwrap() as u32;
    assert_ne!(handle, 0, "a readable file gives a handle");
    let chunk = send(bridge, fake, &[handle, selector("readDataOfLength:"), 5]).unwrap() as u32;
    let host_data = bridge
        .lock()
        .unwrap()
        .host_object(chunk)
        .expect("the data reaches the host");
    assert_eq!(data::bytes(host_data), b"hello");
    assert_eq!(
        send(bridge, fake, &[handle, selector("offsetInFile")]).unwrap(),
        5,
        "offsetInFile as unsigned long long"
    );
    // A 64-bit argument takes the register pair r2:r3.
    send(bridge, fake, &[handle, selector("seekToFileOffset:"), 6, 0]).unwrap();
    let rest = send(bridge, fake, &[handle, selector("readDataToEndOfFile")]).unwrap() as u32;
    let host_rest = bridge
        .lock()
        .unwrap()
        .host_object(rest)
        .expect("the rest reaches the host");
    assert_eq!(data::bytes(host_rest), b"world");
    send(bridge, fake, &[handle, selector("closeFile")]).unwrap();
    assert_eq!(
        send(bridge, fake, &[handle, selector("fileDescriptor")]).unwrap() as i32,
        -1,
        "closed"
    );
    std::fs::remove_dir_all(&folder).unwrap();
}
