//! Tests for 32-bit Core Foundation, CommonCrypto, Foundation constants, and runtime lookups.
//!
//! Verifies guest-heap `CFData`/`NSData` storage and deallocation, 32-bit `CFArray`/`CFDictionary`/
//! `CFNumber`/`CFString` layout conversions, CommonCrypto digests and `CCCrypt`, framework data
//! constants, bundle URL/path queries, `CFRunLoopRunInMode` timeouts, and `class_respondsToSelector`.
//!
//! Uses `super::test_support`, `arm32_bridge::engine::runtime`, `crate::apple::core_data`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime`, `crate::loader`, and
//! `crate::iphone_32bit`.
//!
//! Main parts, in order: Core Foundation string encoding constants followed by the ten test cases.

use std::sync::Arc;

use arm32_bridge::engine::runtime::{self, mem};

use crate::apple::core_data::{collections, crypto, data, foundation, run_loop, string};
use crate::apple::shared::counted;
use crate::apple::shared::test_gate::{open_when_blocking, Gate};
use crate::apple_objects::runtime as objc_runtime;
use crate::loader;

use super::test_support::{alloc, call, cstring, guest_of, host_of, setup};

const CF_UTF8: u32 = 0x0800_0100;
const CF_ASCII: u32 = 0x0600;
const CF_UNICODE: u32 = 0x0100;

#[own_test]
fn cf_data_bytes_live_in_guest_memory_and_follow_the_length() {
    let _guest_bytes = crate::iphone_32bit::tests::guest_data_bytes();
    let source = alloc(5);
    mem().write_bytes(source, b"hello");
    let one = |name: &str, data_handle: u32| call(name, [data_handle, 0, 0, 0], &[]).0;
    let cf_data = call("CFDataCreate", [0, source, 5, 0], &[]).0;
    assert_eq!(one("CFDataGetLength", cf_data), 5);
    let bytes = one("CFDataGetBytePtr", cf_data);
    assert_ne!(bytes, source, "CFDataCreate copies");
    assert_eq!(mem().bytes(bytes, 5), b"hello");

    // A capacity keeps the pointer; the game's writes through it are the data's bytes.
    let fixed = call("CFDataCreateMutable", [0, 16, 0, 0], &[]).0;
    let start = one("CFDataGetMutableBytePtr", fixed);
    assert_ne!(start, 0);
    call("CFDataSetLength", [fixed, 8, 0, 0], &[]);
    assert_eq!(
        one("CFDataGetMutableBytePtr", fixed),
        start,
        "the pointer stays within the capacity"
    );
    assert_eq!(mem().bytes(start, 8), [0; 8], "new length reads as zeros");
    mem().write_bytes(start, b"12345678");
    assert_eq!(one("CFDataGetBytePtr", fixed), start);
    assert_eq!(
        data::bytes(host_of(fixed)),
        b"12345678",
        "the host object holds what the game wrote"
    );
    let message = objc_runtime::send(host_of(fixed), "bytes", &[]);
    assert_eq!(mem().guest(message as *const u8), start, "-bytes is the same memory");

    // Growing past the capacity moves the bytes and keeps them.
    let growing = call("CFDataCreateMutable", [0, 0, 0, 0], &[]).0;
    call("CFDataSetLength", [growing, 4, 0, 0], &[]);
    mem().write_bytes(one("CFDataGetMutableBytePtr", growing), b"abcd");
    call("CFDataSetLength", [growing, 5000, 0, 0], &[]);
    let moved = one("CFDataGetBytePtr", growing);
    assert_eq!(mem().bytes(moved, 4), b"abcd");
    assert!(mem().bytes(moved + 4, 4996).iter().all(|&byte| byte == 0));
    assert_eq!(one("CFDataGetLength", growing), 5000);

    // No copy: the data reads the caller's own bytes.
    let borrowed = call("CFDataCreateWithBytesNoCopy", [0, source, 5, 0], &[]).0;
    assert_eq!(one("CFDataGetBytePtr", borrowed), source);
    assert_eq!(one("CFDataGetLength", borrowed), 5);
}

#[own_test]
fn released_data_gives_its_guest_heap_bytes_back() {
    let (guest_bytes, _serial) = crate::iphone_32bit::tests::guest_data_bytes();
    const SIZE: u32 = 4 << 20;
    let arena = || runtime::heap().arena_size();
    let malloc = || runtime::heap().malloc(SIZE);
    let text = || {
        let block = malloc();
        mem().write_bytes(block, b"hi");
        block
    };
    let live = |guest: u32| runtime::heap().not_owned(guest).is_none();
    let (data_class, mutable_class) = (
        objc_runtime::class_named("NSData"),
        objc_runtime::class_named("NSMutableData"),
    );
    let before = arena();
    // 12 rounds of 9 blocks of 4 MiB each: 432 MiB if nothing came back.
    for _ in 0..12 {
        // Strings over handed-over bytes take them over (default deallocator, freeWhenDone).
        call("CFStringCreateWithBytesNoCopy", [0, text(), 2, CF_UTF8], &[0, 0]);
        let ns_string = objc_runtime::send(objc_runtime::class_named("NSString"), "alloc", &[]);
        objc_runtime::send(
            ns_string,
            "initWithBytesNoCopy:length:encoding:freeWhenDone:",
            &[mem().host(text()) as usize, 2, 4, 1],
        );
        // Core Foundation from game code: Create is +1, CFRelease the last.
        let cf_data = call("CFDataCreateMutable", [0, SIZE, 0, 0], &[]).0;
        call("CFRelease", [cf_data, 0, 0, 0], &[]);
        // No copy with the default deallocator: the data frees the game's bytes.
        let given = call("CFDataCreateWithBytesNoCopy", [0, malloc(), SIZE, 0], &[]).0;
        call("CFRelease", [given, 0, 0, 0], &[]);
        // Convenience constructors are autoreleased: gone when their pool drains.
        let pool = counted::pool_push();
        let made = objc_runtime::send(mutable_class, "dataWithCapacity:", &[SIZE as usize]);
        let handed = objc_runtime::send(
            data_class,
            "dataWithBytesNoCopy:length:",
            &[mem().host(malloc()) as usize, SIZE as usize],
        );
        // alloc/init, copy and mutableCopy are +1: they outlive the pool.
        let owned = objc_runtime::send(
            objc_runtime::send(mutable_class, "alloc", &[]),
            "initWithLength:",
            &[SIZE as usize],
        );
        let (copy, mutable_copy) = (
            objc_runtime::send(owned, "copy", &[]),
            objc_runtime::send(owned, "mutableCopy", &[]),
        );
        counted::pool_pop(pool);
        assert_eq!(
            (counted::count(made), counted::count(handed)),
            (None, None),
            "drained with the pool"
        );
        assert_eq!(
            [owned, copy, mutable_copy].map(counted::count),
            [Some(1); 3],
            "+1 results survive the pool"
        );
        for object in [owned, copy, mutable_copy] {
            objc_runtime::send(object, "release", &[]);
        }
    }
    let grown = arena() - before;
    assert!(
        grown < 64 << 20,
        "the heap grew {} MiB: released data kept their bytes",
        grown >> 20
    );

    // Bytes the caller keeps are never freed: kCFAllocatorNull, freeWhenDone:NO.
    let null_allocator =
        mem().read_u32(crate::iphone_32bit::data_address("kCFAllocatorNull").expect("kCFAllocatorNull"));
    let kept = text();
    let borrowed = call("CFDataCreateWithBytesNoCopy", [0, kept, SIZE, null_allocator], &[]).0;
    call("CFRelease", [borrowed, 0, 0, 0], &[]);
    let pool = counted::pool_push();
    objc_runtime::send(
        data_class,
        "dataWithBytesNoCopy:length:freeWhenDone:",
        &[mem().host(kept) as usize, 16, 0],
    );
    counted::pool_pop(pool);
    let cf_string = call(
        "CFStringCreateWithBytesNoCopy",
        [0, kept, 2, CF_UTF8],
        &[0, null_allocator],
    )
    .0;
    assert_eq!(string::get(host_of(cf_string)), "hi");
    assert!(live(kept), "the caller's bytes are still the caller's");
    runtime::heap().free(kept);

    // Once the 32-bit session lets go, new bytes come from the host's heap again.
    drop(guest_bytes);
    let after = data::make(b"x");
    let at = objc_runtime::send(after, "bytes", &[]).wrapping_sub(mem().host(0) as usize);
    assert!(at >> 32 != 0, "data bytes still made in guest memory");
}

#[own_test]
fn cf_collections_and_numbers_use_32_bit_words() {
    setup();
    let (first, second) = (string::make("a"), string::make("b"));
    let array = guest_of(collections::array_from(&[first, second, first]));
    assert_eq!(call("CFArrayGetCount", [array, 0, 0, 0], &[]).0, 3);
    // CFArrayGetValues(array, CFRange {1, 2}, values): two 4-byte words, nothing past them.
    let values = alloc(12);
    mem().write_u32(values + 8, 0xDEAD_BEEF);
    call("CFArrayGetValues", [array, 1, 2, values], &[]);
    assert_eq!(
        [
            mem().read_u32(values),
            mem().read_u32(values + 4),
            mem().read_u32(values + 8)
        ],
        [guest_of(second), guest_of(first), 0xDEAD_BEEF]
    );

    let dictionary = guest_of(collections::dictionary_from(&[(first, second)]));
    assert_eq!(call("CFDictionaryGetCount", [dictionary, 0, 0, 0], &[]).0, 1);
    let (keys, objects) = (alloc(8), alloc(8));
    mem().write_u32(keys + 4, 0xDEAD_BEEF);
    call("CFDictionaryGetKeysAndValues", [dictionary, keys, objects, 0], &[]);
    assert_eq!(
        [mem().read_u32(keys), mem().read_u32(objects), mem().read_u32(keys + 4)],
        [guest_of(first), guest_of(second), 0xDEAD_BEEF]
    );
    call("CFDictionaryGetKeysAndValues", [dictionary, keys, 0, 0], &[]);

    // kCFNumberLongType (10) is 4 bytes here and kCFNumberCGFloatType (16) a float.
    let value = alloc(8);
    mem().write_u32(value, -7i32 as u32);
    mem().write_u32(value + 4, 0x7FFF_FFFF);
    let long = call("CFNumberCreate", [0, 10, value, 0], &[]).0;
    assert_eq!(collections::number_as_i64(host_of(long)), -7);
    mem().write_u32(value, 2.5f32.to_bits());
    let float = call("CFNumberCreate", [0, 16, value, 0], &[]).0;
    assert_eq!(collections::number_as_f64(host_of(float)), 2.5);

    let other_first = guest_of(string::make("a"));
    assert_eq!(call("CFEqual", [guest_of(first), other_first, 0, 0], &[]).0, 1);
    assert_eq!(call("CFEqual", [guest_of(first), guest_of(second), 0, 0], &[]).0, 0);
    assert_eq!(
        call("CFHash", [guest_of(first), 0, 0, 0], &[]).0,
        call("CFHash", [other_first, 0, 0, 0], &[]).0
    );
}

#[own_test]
fn cf_string_bytes_use_32_bit_ranges_and_counts() {
    setup();
    let text = guest_of(string::make("h\u{e9}llo"));
    assert_eq!(call("CFStringGetLength", [text, 0, 0, 0], &[]).0, 5);
    let (buffer, used) = (alloc(16), alloc(8));
    mem().write_u32(used + 4, 0xDEAD_BEEF);
    // CFStringGetBytes(string, CFRange {1, 3}, UTF-8, loss byte, external, buffer, room, &used).
    let converted = call("CFStringGetBytes", [text, 1, 3, CF_UTF8], &[0, 0, buffer, 16, used]).0;
    assert_eq!((converted, mem().read_u32(used)), (3, 4));
    assert_eq!(mem().bytes(buffer, 4), "\u{e9}ll".as_bytes());
    assert_eq!(mem().read_u32(used + 4), 0xDEAD_BEEF, "a 4-byte CFIndex was written");
    let converted = call(
        "CFStringGetBytes",
        [text, 0, 5, CF_ASCII],
        &[b'?' as u32, 0, buffer, 16, used],
    )
    .0;
    assert_eq!((converted, mem().bytes(buffer, 5)), (5, &b"h?llo"[..]));
    // CFStringCreateWithBytes(allocator, bytes, count, encoding, external representation).
    mem().write_bytes(buffer, &[0xFF, 0xFE, b'h', 0, b'i', 0]);
    let made = call("CFStringCreateWithBytes", [0, buffer, 6, CF_UNICODE], &[1]).0;
    assert_eq!(string::get(host_of(made)), "hi");
    assert_eq!(call("CFStringGetMaximumSizeForEncoding", [5, CF_UTF8, 0, 0], &[]).0, 15);
}

#[own_test]
fn digest_contexts_stay_inside_apples_sizes() {
    let input = alloc(3);
    mem().write_bytes(input, b"abc");
    let kinds: [(&str, u32, Vec<u8>); 3] = [
        ("CC_MD5", 92, crypto::md5(b"abc").to_vec()),
        ("CC_SHA1", 96, crypto::sha1(b"abc").to_vec()),
        ("CC_SHA256", 104, crypto::sha256(b"abc").to_vec()),
    ];
    for (prefix, size, expected) in kinds {
        let context = alloc(size + 4);
        mem().write_u32(context + size, 0xDEAD_BEEF);
        assert_eq!(call(&format!("{prefix}_Init"), [context, 0, 0, 0], &[]).0, 1);
        call(&format!("{prefix}_Update"), [context, input, 1, 0], &[]);
        call(&format!("{prefix}_Update"), [context, input + 1, 2, 0], &[]);
        let out = alloc(32);
        assert_eq!(call(&format!("{prefix}_Final"), [out, context, 0, 0], &[]).0, 1);
        assert_eq!(mem().bytes(out, expected.len()), &expected[..], "{prefix}");
        assert_eq!(
            mem().read_u32(context + size),
            0xDEAD_BEEF,
            "{prefix} wrote past its {size}-byte context"
        );
    }
}

#[own_test]
fn cccrypt_round_trips_with_32_bit_sizes() {
    // CCCrypt(op, alg, options, key | key length, iv, in, in length, out,
    // room, &moved): the last seven on the stack, size_t 4 bytes.
    let (key, text, sealed, opened, moved) = (alloc(16), alloc(5), alloc(32), alloc(32), alloc(8));
    mem().write_bytes(key, b"0123456789abcdef");
    mem().write_bytes(text, b"hello");
    mem().write_u32(moved + 4, 0xDEAD_BEEF);
    let crypt = |operation: u32, input: u32, length: u32, out: u32, room: u32| {
        call(
            "CCCrypt",
            [operation, 0, 1 | 2, key],
            &[16, 0, input, length, out, room, moved],
        )
        .0 as i32
    };
    assert_eq!(crypt(0, text, 5, sealed, 32), 0, "AES-128 ECB with PKCS7 padding");
    assert_eq!(mem().read_u32(moved), 16, "one padded block");
    assert_eq!(mem().read_u32(moved + 4), 0xDEAD_BEEF, "moved is a 4-byte size_t");
    assert_ne!(mem().bytes(sealed, 5), b"hello");
    assert_eq!(crypt(1, sealed, 16, opened, 32), 0);
    assert_eq!((mem().read_u32(moved), mem().bytes(opened, 5)), (5, &b"hello"[..]));
    assert_eq!(crypt(0, text, 5, sealed, 8), -4301, "kCCBufferTooSmall");
    assert_eq!(mem().read_u32(moved), 16, "with the room it needs");
}

#[own_test]
fn foundation_constants_have_32_bit_forms() {
    setup();
    let word = |name: &str| mem().read_u32(crate::iphone_32bit::data_address(name).unwrap_or_else(|| panic!("{name}")));
    assert_eq!(word("vm_page_size"), 4096);
    assert_eq!(word("OBJC_IVAR_$_NSObject.isa"), 0);
    let ndr = crate::iphone_32bit::data_address("NDR_record").unwrap();
    assert_eq!(mem().bytes(ndr, 8), [0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(f32::from_bits(word("UIWindowLevelStatusBar")), 1000.0);
    let object = |name: &str| host_of(word(name));
    assert_eq!(
        string::get(object("kCAMediaTimingFunctionEaseInEaseOut")),
        "easeInEaseOut"
    );
    assert_eq!(string::get(object("kSecClassKey")), "keys");
    assert!(collections::number_as_f64(object("kCFNumberNaN")).is_nan());
    assert_eq!(
        object("kCFNull"),
        objc_runtime::send(objc_runtime::class_named("NSNull"), "null", &[])
    );
    assert_eq!(string::get(object("NSFileModificationDate")), "NSFileModificationDate");
    // Read straight away by games that schedule notifications or watch the music library.
    for name in [
        "UILocalNotificationDefaultSoundName",
        "UIApplicationDidChangeStatusBarFrameNotification",
        "MPMediaLibraryDidChangeNotification",
        "MPMusicPlayerControllerNowPlayingItemDidChangeNotification",
        "MPMusicPlayerControllerPlaybackStateDidChangeNotification",
    ] {
        assert_eq!(string::get(object(name)), name);
    }
    assert_eq!(string::get(object("MPMediaItemPropertyPersistentID")), "persistentID");
    let insets = crate::iphone_32bit::data_address("UIEdgeInsetsZero").expect("UIEdgeInsetsZero");
    assert_eq!(mem().bytes(insets, 16), [0; 16], "four float zeros");
    let version =
        crate::iphone_32bit::data_address("kCFCoreFoundationVersionNumber").expect("kCFCoreFoundationVersionNumber");
    assert_eq!(
        f64::from_bits(mem().read_u64(version)),
        793.0,
        "iOS 6.1's CoreFoundation version"
    );
}

#[own_test]
fn the_bundle_url_path_is_the_bundle_path() {
    setup();
    if loader::try_app_folder().is_none() {
        // An existing folder, so other tests can put their pictures there too.
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        loader::set_guest32_app("", &folder);
    }
    let bundle = call("CFBundleGetMainBundle", [0; 4], &[]).0;
    assert_ne!(bundle, 0);
    assert_eq!(
        bundle,
        guest_of(objc_runtime::send(
            objc_runtime::class_named("NSBundle"),
            "mainBundle",
            &[]
        )),
        "the same object as +[NSBundle mainBundle]"
    );
    let url = call("CFBundleCopyBundleURL", [bundle, 0, 0, 0], &[]).0;
    assert_ne!(url, 0);
    let path = call("CFURLCopyFileSystemPath", [url, 0, 0, 0], &[]).0;
    assert_eq!(string::get(host_of(path)), loader::app_folder());
    // A non-file URL has no file system path.
    let remote = guest_of(objc_runtime::send(
        objc_runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("http://example.com/a")],
    ));
    assert_eq!(call("CFURLCopyFileSystemPath", [remote, 0, 0, 0], &[]).0, 0);
    // NSHomeDirectory is the same string the host already hands to 64-bit games.
    let home = call("NSHomeDirectory", [0; 4], &[]).0;
    assert_eq!(string::get(host_of(home)), foundation::home());
}

#[own_test]
fn cf_run_loop_run_in_mode_takes_the_guest_double_and_times_out() {
    setup();
    let mode = guest_of(string::make("kCFRunLoopDefaultMode"));
    let run = |seconds: f64, return_after: u32| {
        let bits = seconds.to_bits();
        call(
            "CFRunLoopRunInMode",
            [mode, bits as u32, (bits >> 32) as u32, return_after],
            &[],
        )
        .0
    };
    run_loop::as_main(|| {
        assert_eq!(run(0.0, 0), 3, "kCFRunLoopRunTimedOut");
        // A long time keeps the loop asleep until work arrives. With its halves swapped it reads
        // as next to nothing, and the run ends before any can.
        let asleep = Arc::new(Gate::new());
        let run_loop = run_loop::this_threads_loop();
        let poster = std::thread::spawn({
            let asleep = asleep.clone();
            move || {
                asleep.wait();
                run_loop::post_to(run_loop, run_loop::Work::Native(Box::new(|| {})));
            }
        });
        open_when_blocking(&asleep);
        let result = run(1000.0, 1);
        asleep.open();
        poster.join().unwrap();
        assert_eq!(result, 4, "the timeout double arrived");
    });
}

#[own_test]
fn class_responds_to_selector_answers_for_framework_classes() {
    setup();
    let _ = crate::iphone_32bit::objects::wire::test_bridge();
    let selector = |name: &str| call("sel_registerName", [cstring(name), 0, 0, 0], &[]).0;
    let class = call("objc_getClass", [cstring("NSString"), 0, 0, 0], &[]).0;
    assert_ne!(class, 0);
    assert_eq!(
        call("class_respondsToSelector", [class, selector("length"), 0, 0], &[]).0,
        1
    );
    assert_eq!(
        call(
            "class_respondsToSelector",
            [class, selector("noSuchSelectorAnywhere"), 0, 0],
            &[]
        )
        .0,
        0
    );
    assert_eq!(
        call("class_respondsToSelector", [0, selector("length"), 0, 0], &[]).0,
        0
    );
}

#[own_test]
fn cf_raw_collections_and_callbacks_bridge_32bit() {
    setup();

    // 1. Raw NULL-callback CFArray and CFDictionary keep arbitrary 32-bit integers without crashing.
    let raw_array = call("CFArrayCreateMutable", [0, 0, 0, 0], &[]).0;
    call("CFArrayAppendValue", [raw_array, 0x1234_5678, 0, 0], &[]);
    assert_eq!(call("CFArrayGetCount", [raw_array, 0, 0, 0], &[]).0, 1);
    assert_eq!(call("CFArrayGetValueAtIndex", [raw_array, 0, 0, 0], &[]).0, 0x1234_5678);
    assert_eq!(call("CFArrayContainsValue", [raw_array, 0, 1, 0x1234_5678], &[]).0, 1);

    let raw_dictionary = call("CFDictionaryCreateMutable", [0, 0, 0, 0], &[]).0;
    call(
        "CFDictionarySetValue",
        [raw_dictionary, 0x0000_007B, 0xCAFE_BABE, 0],
        &[],
    );
    assert_eq!(
        call("CFDictionaryGetValue", [raw_dictionary, 0x7B, 0, 0], &[]).0,
        0xCAFE_BABE
    );
    let found_out = alloc(4);
    assert_eq!(
        call(
            "CFDictionaryGetValueIfPresent",
            [raw_dictionary, 0x7B, found_out, 0],
            &[]
        )
        .0,
        1
    );
    assert_eq!(mem().read_u32(found_out), 0xCAFE_BABE);

    // 2. Standard kCFTypeArrayCallBacks (exact address and by-value copy) bridge ObjC strings.
    let array_callbacks = crate::iphone_32bit::data_address("kCFTypeArrayCallBacks").expect("callbacks");
    assert_ne!(mem().read_u32(array_callbacks + 4), 0, "callable retain stub");
    let copied_callbacks = alloc(20);
    for index in 0..5u32 {
        mem().write_u32(
            copied_callbacks + index * 4,
            mem().read_u32(array_callbacks + index * 4),
        );
    }
    for table in [array_callbacks, copied_callbacks] {
        let object_array = call("CFArrayCreateMutable", [0, 0, table, 0], &[]).0;
        let greeting = guest_of(string::make("hello"));
        call("CFArrayAppendValue", [object_array, greeting, 0, 0], &[]);
        let fetched = call("CFArrayGetValueAtIndex", [object_array, 0, 0, 0], &[]).0;
        assert_eq!(string::get(host_of(fetched)), "hello");
    }

    // 3. Copied CFType bag keeps object bridging intact; raw bag/heap preserve 32-bit integers.
    let bag_callbacks = crate::iphone_32bit::data_address("kCFTypeBagCallBacks").expect("bag callbacks");
    let object_bag = call("CFBagCreateMutable", [0, 0, bag_callbacks, 0], &[]).0;
    call("CFBagAddValue", [object_bag, guest_of(string::make("ruby")), 0, 0], &[]);
    let copied_bag = call("CFBagCreateCopy", [0, object_bag, 0, 0], &[]).0;
    let bag_item = call("CFBagGetValue", [copied_bag, guest_of(string::make("ruby")), 0, 0], &[]).0;
    assert_eq!(string::get(host_of(bag_item)), "ruby");

    let raw_bag = call("CFBagCreateMutable", [0, 0, 0, 0], &[]).0;
    call("CFBagAddValue", [raw_bag, 42, 0, 0], &[]);
    call("CFBagAddValue", [raw_bag, 42, 0, 0], &[]);
    assert_eq!(call("CFBagGetCountOfValue", [raw_bag, 42, 0, 0], &[]).0, 2);

    let raw_heap = call("CFBinaryHeapCreate", [0, 0, 0, 0], &[]).0;
    call("CFBinaryHeapAddValue", [raw_heap, 90, 0, 0], &[]);
    call("CFBinaryHeapAddValue", [raw_heap, 15, 0, 0], &[]);
    assert_eq!(call("CFBinaryHeapGetMinimum", [raw_heap, 0, 0, 0], &[]).0, 15);
}

#[own_test]
fn cf_allocator_uses_guest_heap_on_32bit() {
    setup();
    let block = call("CFAllocatorAllocate", [0, 16, 0, 0], &[]).0;
    assert_ne!(block, 0);
    mem().write_u32(block, 0xA1B2_C3D4);
    let grown = call("CFAllocatorReallocate", [0, block, 64, 0], &[]).0;
    assert_ne!(grown, 0);
    assert_eq!(mem().read_u32(grown), 0xA1B2_C3D4);
    call("CFAllocatorDeallocate", [0, grown, 0, 0], &[]);
}

#[own_test]
fn cf_gregorian_calendar_and_streams_bridge_32bit() {
    setup();

    // 28-byte ARMv7 CFGregorianUnits (seconds at offset 20) & 16-byte CFGregorianDate sret.
    let units_out = alloc(28);
    let zero_bits = 0.0f64.to_bits();
    let day_bits = 86_405.5f64.to_bits();
    call(
        "CFAbsoluteTimeGetDifferenceAsGregorianUnits",
        [units_out, day_bits as u32, (day_bits >> 32) as u32, zero_bits as u32],
        &[(zero_bits >> 32) as u32, 0, 0x3F],
    );
    assert_eq!(mem().read_u32(units_out + 8), 1);
    let seconds = f64::from_bits(mem().read_u64(units_out + 20));
    assert!((seconds - 5.5).abs() < 1e-6, "got {seconds}");

    let date_out = alloc(16);
    call(
        "CFAbsoluteTimeGetGregorianDate",
        [date_out, zero_bits as u32, (zero_bits >> 32) as u32, 0],
        &[],
    );
    assert_eq!(mem().read_u32(date_out) as i32, 2001);

    // CFCalendarComposeAbsoluteTime / DecomposeAbsoluteTime variadic 32-bit calls.
    let calendar_id_address = crate::iphone_32bit::data_address("kCFGregorianCalendar").expect("gregorian");
    let calendar_id = mem().read_u32(calendar_id_address);
    let calendar = call("CFCalendarCreateWithIdentifier", [0, calendar_id, 0, 0], &[]).0;
    let time_out = alloc(8);
    let format_spec = cstring("yMd");
    assert_eq!(
        call(
            "CFCalendarComposeAbsoluteTime",
            [calendar, time_out, format_spec, 2024],
            &[7, 4],
        )
        .0,
        1
    );
    let composed_bits = mem().read_u64(time_out);
    let (year_out, month_out, day_out) = (alloc(4), alloc(4), alloc(4));
    assert_eq!(
        call(
            "CFCalendarDecomposeAbsoluteTime",
            [
                calendar,
                composed_bits as u32,
                (composed_bits >> 32) as u32,
                format_spec,
            ],
            &[year_out, month_out, day_out],
        )
        .0,
        1
    );
    assert_eq!(
        (
            mem().read_u32(year_out) as i32,
            mem().read_u32(month_out) as i32,
            mem().read_u32(day_out) as i32
        ),
        (2024, 7, 4)
    );

    // CFWriteStreamGetError uses 8-byte sret on ARMv7, and CFBundleGetFunctionPointerForName finds stubs.
    let writer = call("CFWriteStreamCreateWithAllocatedBuffers", [0, 0, 0, 0], &[]).0;
    let error_out = alloc(8);
    call("CFWriteStreamGetError", [error_out, writer, 0, 0], &[]);
    assert_eq!((mem().read_u32(error_out), mem().read_u32(error_out + 4)), (0, 0));

    let stub = call(
        "CFBundleGetFunctionPointerForName",
        [0, guest_of(string::make("CFArrayGetCount")), 0, 0],
        &[],
    )
    .0;
    assert_ne!(stub, 0);
    assert_eq!(
        call(
            "CFBundleGetFunctionPointerForName",
            [0, guest_of(string::make("CFNoSuchFunctionAnywhere")), 0, 0],
            &[],
        )
        .0,
        0
    );
}
