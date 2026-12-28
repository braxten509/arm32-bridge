//! End-to-end 64-bit symbol tests for expanded CoreFoundation APIs and constants.
//!
//! Compiled under `#[cfg(feature = "own_tests")]` by `super::mod`. Invokes registered C symbols through
//! `crate::loader::symbols::lookup` to verify allocators, bit vectors, strings, and standard/raw
//! collections (`CFArray`, `CFDictionary`, `CFBag`, `CFSet`, `CFTree`, `CFBinaryHeap`).
//!
//! Also covers attributed strings, character sets, URLs, calendars/Gregorian dates, formatters,
//! preferences, property lists, notification center, run-loop items, message ports, file
//! security, sockets, and streams (memory, file, allocated buffer, bound pair).
//!
//! Uses `crate::apple::core_data::{data, string}`, `crate::loader::{run::setup, symbols}`, and
//! `super::{CFGregorianDate, CFGregorianUnits, CFPortContext, CFRange, CFStreamError, CFTreeContext}`.
//!
//! Main parts, in order: symbol lookup helpers and grouped integration tests.

use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};

use crate::apple::core_data::{data, string};
use crate::loader::symbols::{self, Kind};

use super::{
    calendar_compose_values, calendar_decompose_values, is_raw_bag, CFGregorianDate, CFGregorianUnits, CFPortContext,
    CFRange, CFStreamError, CFTreeContext, SixFieldCallBacks,
};

const XML_PLIST_FORMAT: isize = 100;
const BINARY_PLIST_FORMAT: isize = 200;
const FS_REF_BYTES: usize = 80;

static MESSAGE_REPLY_CALLS: AtomicI32 = AtomicI32::new(0);
static NOTIFICATION_HITS: AtomicI32 = AtomicI32::new(0);
static LAST_NOTIFICATION_OBJECT: AtomicUsize = AtomicUsize::new(0);
static SOURCE_PERFORM_HITS: AtomicI32 = AtomicI32::new(0);
static BAG_RETAIN_COUNT: AtomicI32 = AtomicI32::new(0);
static BAG_RELEASE_COUNT: AtomicI32 = AtomicI32::new(0);

extern "C" fn count_bag_retain(_allocator: usize, value: usize) -> usize {
    BAG_RETAIN_COUNT.fetch_add(1, Ordering::Relaxed);
    value
}

extern "C" fn count_bag_release(_allocator: usize, _value: usize) {
    BAG_RELEASE_COUNT.fetch_add(1, Ordering::Relaxed);
}

extern "C" fn equal_mod_ten(first: usize, second: usize) -> bool {
    first % 10 == second % 10
}

fn init() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

fn function<T: Copy>(name: &str) -> T {
    let Some((address, Kind::Function)) = symbols::lookup(name) else {
        panic!("missing CoreFoundation function symbol {name}");
    };
    unsafe { std::mem::transmute_copy(&address) }
}

fn data_address(name: &str) -> usize {
    let Some((address, Kind::Data)) = symbols::lookup(name) else {
        panic!("missing CoreFoundation data symbol {name}");
    };
    address
}

fn data_word(name: &str) -> usize {
    unsafe { *(data_address(name) as *const usize) }
}

extern "C" fn compare_integers(first: usize, second: usize, _context: usize) -> isize {
    first.cmp(&second) as isize
}

extern "C" fn local_port_callback(_local: usize, message_id: i32, payload: usize, _info: usize) -> usize {
    MESSAGE_REPLY_CALLS.fetch_add(1, Ordering::Relaxed);
    let mut bytes = if payload != 0 {
        data::bytes(payload).to_vec()
    } else {
        Vec::new()
    };
    bytes.push(message_id as u8);
    data::make(&bytes)
}

extern "C" fn notification_callback(_center: usize, _observer: usize, _name: usize, object: usize, _user_info: usize) {
    NOTIFICATION_HITS.fetch_add(1, Ordering::Relaxed);
    LAST_NOTIFICATION_OBJECT.store(object, Ordering::Relaxed);
}

extern "C" fn source_perform_callback(_info: usize) {
    SOURCE_PERFORM_HITS.fetch_add(1, Ordering::Relaxed);
}

#[own_test]
fn allocators_bit_vectors_constants_and_strings_work() {
    init();
    assert_eq!(string::get(data_word("kCFGregorianCalendar")), "gregorian");
    assert_eq!(string::get(data_word("kCFURLNameKey")), "NSURLNameKey");
    assert_eq!(
        string::get(data_word("kCFStreamPropertyDataWritten")),
        "kCFStreamPropertyDataWritten"
    );
    let epoch_1970 = unsafe { *(data_address("kCFAbsoluteTimeIntervalSince1970") as *const f64) };
    assert!((epoch_1970 - 978_307_200.0).abs() < 1e-6);

    let allocate: unsafe extern "C" fn(usize, isize, usize) -> *mut u8 = function("CFAllocatorAllocate");
    let reallocate: unsafe extern "C" fn(usize, *mut u8, isize, usize) -> *mut u8 = function("CFAllocatorReallocate");
    let deallocate: unsafe extern "C" fn(usize, *mut u8) = function("CFAllocatorDeallocate");
    unsafe {
        let block = allocate(0, 16, 0);
        assert!(!block.is_null());
        *block = 0x5A;
        let grown = reallocate(0, block, 64, 0);
        assert!(!grown.is_null());
        assert_eq!(*grown, 0x5A);
        deallocate(0, grown);
    }

    let create_bits: unsafe extern "C" fn(usize, isize) -> usize = function("CFBitVectorCreateMutable");
    let set_count: unsafe extern "C" fn(usize, isize) = function("CFBitVectorSetCount");
    let set_bit: unsafe extern "C" fn(usize, isize, u32) = function("CFBitVectorSetBitAtIndex");
    let count_bit: unsafe extern "C" fn(usize, CFRange, u32) -> isize = function("CFBitVectorGetCountOfBit");
    let flip_all: unsafe extern "C" fn(usize, CFRange) = function("CFBitVectorFlipBits");
    let range = CFRange { location: 0, length: 8 };
    unsafe {
        let bits = create_bits(0, 8);
        set_count(bits, 8);
        set_bit(bits, 1, 1);
        set_bit(bits, 5, 1);
        assert_eq!(count_bit(bits, range, 1), 2);
        flip_all(bits, range);
        assert_eq!(count_bit(bits, range, 1), 6);
    }

    let format_string: unsafe extern "C" fn(usize, usize, usize, *const u64) -> usize =
        function("CFStringCreateWithFormatAndArguments");
    let find_all: unsafe extern "C" fn(usize, usize, usize, CFRange, usize) -> usize =
        function("CFStringCreateArrayWithFindResults");
    let array_count: unsafe extern "C" fn(usize) -> isize = function("CFArrayGetCount");
    let array_at: unsafe extern "C" fn(usize, isize) -> usize = function("CFArrayGetValueAtIndex");
    let release: unsafe extern "C" fn(usize) = function("CFRelease");
    unsafe {
        let format_arguments = [42u64, string::make("pts") as u64];
        let formatted = format_string(0, 0, string::make("score=%d %@"), format_arguments.as_ptr());
        assert_eq!(string::get(formatted), "score=42 pts");
        let haystack = string::make("ababa");
        let needle = string::make("ba");
        let matches = find_all(0, haystack, needle, CFRange { location: 0, length: 5 }, 0);
        assert_eq!(array_count(matches), 2);
        let first_range = *(array_at(matches, 0) as *const CFRange);
        assert_eq!((first_range.location, first_range.length), (1, 2));
        assert_eq!(
            find_all(0, haystack, string::make("zzz"), CFRange { location: 0, length: 5 }, 0),
            0
        );
        release(matches);
        release(formatted);
    }

    let tokenizer_create: unsafe extern "C" fn(usize, usize, CFRange, usize, usize) -> usize =
        function("CFStringTokenizerCreate");
    let tokenizer_advance: unsafe extern "C" fn(usize) -> usize = function("CFStringTokenizerAdvanceToNextToken");
    let tokenizer_range: unsafe extern "C" fn(usize) -> CFRange = function("CFStringTokenizerGetCurrentTokenRange");
    unsafe {
        let sentence = string::make("hello world");
        let tokenizer = tokenizer_create(
            0,
            sentence,
            CFRange {
                location: 0,
                length: 11,
            },
            0,
            0,
        );
        assert_ne!(tokenizer_advance(tokenizer), 0);
        let first = tokenizer_range(tokenizer);
        assert_eq!((first.location, first.length), (0, 5));
        assert_ne!(tokenizer_advance(tokenizer), 0);
        let second = tokenizer_range(tokenizer);
        assert_eq!((second.location, second.length), (6, 5));
        release(tokenizer);
    }
}

#[own_test]
fn collections_raw_and_object_variants_work() {
    init();
    let array_mutable: unsafe extern "C" fn(usize, isize, usize) -> usize = function("CFArrayCreateMutable");
    let array_append: unsafe extern "C" fn(usize, usize) = function("CFArrayAppendValue");
    let array_sort: unsafe extern "C" fn(usize, CFRange, extern "C" fn(usize, usize, usize) -> isize, usize) =
        function("CFArraySortValues");
    let array_search: unsafe extern "C" fn(
        usize,
        CFRange,
        usize,
        extern "C" fn(usize, usize, usize) -> isize,
        usize,
    ) -> isize = function("CFArrayBSearchValues");
    let array_at: unsafe extern "C" fn(usize, isize) -> usize = function("CFArrayGetValueAtIndex");
    unsafe {
        let raw_array = array_mutable(0, 0, 0);
        for item in [30usize, 10, 20] {
            array_append(raw_array, item);
        }
        let full = CFRange { location: 0, length: 3 };
        array_sort(raw_array, full, compare_integers, 0);
        assert_eq!(array_at(raw_array, 0), 10);
        assert_eq!(array_at(raw_array, 2), 30);
        assert_eq!(array_search(raw_array, full, 20, compare_integers, 0), 1);
    }

    let dict_mutable: unsafe extern "C" fn(usize, isize, usize, usize) -> usize = function("CFDictionaryCreateMutable");
    let dict_set: unsafe extern "C" fn(usize, usize, usize) = function("CFDictionarySetValue");
    let dict_get: unsafe extern "C" fn(usize, usize) -> usize = function("CFDictionaryGetValue");
    let dict_count: unsafe extern "C" fn(usize) -> isize = function("CFDictionaryGetCount");
    unsafe {
        let raw_dictionary = dict_mutable(0, 0, 0, 0);
        dict_set(raw_dictionary, 0x1001, 0x2002);
        dict_set(raw_dictionary, 0x1003, 0x2004);
        assert_eq!(dict_count(raw_dictionary), 2);
        assert_eq!(dict_get(raw_dictionary, 0x1001), 0x2002);

        let object_dictionary = dict_mutable(
            0,
            0,
            data_address("kCFTypeDictionaryKeyCallBacks"),
            data_address("kCFTypeDictionaryValueCallBacks"),
        );
        let key = string::make("hero");
        let value = string::make("knight");
        dict_set(object_dictionary, key, value);
        assert_eq!(string::get(dict_get(object_dictionary, string::make("hero"))), "knight");
    }

    let bag_mutable: unsafe extern "C" fn(usize, isize, usize) -> usize = function("CFBagCreateMutable");
    let bag_add: unsafe extern "C" fn(usize, usize) = function("CFBagAddValue");
    let bag_replace: unsafe extern "C" fn(usize, usize) = function("CFBagReplaceValue");
    let bag_copy: unsafe extern "C" fn(usize, usize) -> usize = function("CFBagCreateCopy");
    let bag_remove_all: unsafe extern "C" fn(usize) = function("CFBagRemoveAllValues");
    let bag_count_of: unsafe extern "C" fn(usize, usize) -> isize = function("CFBagGetCountOfValue");
    let set_mutable: unsafe extern "C" fn(usize, isize, usize) -> usize = function("CFSetCreateMutable");
    let set_add: unsafe extern "C" fn(usize, usize) = function("CFSetAddValue");
    let set_contains: unsafe extern "C" fn(usize, usize) -> bool = function("CFSetContainsValue");
    let heap_create: unsafe extern "C" fn(usize, isize, usize, usize) -> usize = function("CFBinaryHeapCreate");
    let heap_add: unsafe extern "C" fn(usize, usize) = function("CFBinaryHeapAddValue");
    let heap_min: unsafe extern "C" fn(usize) -> usize = function("CFBinaryHeapGetMinimum");
    let heap_pop: unsafe extern "C" fn(usize) = function("CFBinaryHeapRemoveMinimumValue");
    let tree_create: unsafe extern "C" fn(usize, *const CFTreeContext) -> usize = function("CFTreeCreate");
    let tree_append: unsafe extern "C" fn(usize, usize) = function("CFTreeAppendChild");
    let tree_children: unsafe extern "C" fn(usize) -> isize = function("CFTreeGetChildCount");
    unsafe {
        let bag = bag_mutable(0, 0, 0);
        bag_add(bag, 77);
        bag_add(bag, 77);
        assert_eq!(bag_count_of(bag, 77), 2);

        BAG_RETAIN_COUNT.store(0, Ordering::Relaxed);
        BAG_RELEASE_COUNT.store(0, Ordering::Relaxed);
        let counted_callbacks = SixFieldCallBacks {
            version: 0,
            retain: Some(count_bag_retain),
            release: Some(count_bag_release),
            copy_description: None,
            equal: Some(equal_mod_ten),
            hash: None,
        };
        let counted_bag = bag_mutable(0, 0, std::ptr::from_ref(&counted_callbacks) as usize);
        bag_add(counted_bag, 13);
        bag_add(counted_bag, 23);
        assert_eq!(bag_count_of(counted_bag, 33), 2);
        bag_replace(counted_bag, 43);
        assert_eq!(bag_count_of(counted_bag, 43), 2);
        bag_remove_all(counted_bag);
        assert_eq!(
            (
                BAG_RETAIN_COUNT.load(Ordering::Relaxed),
                BAG_RELEASE_COUNT.load(Ordering::Relaxed)
            ),
            (2, 2)
        );

        let type_bag = bag_mutable(0, 0, data_address("kCFTypeBagCallBacks"));
        bag_add(type_bag, string::make("gem"));
        let copied_bag = bag_copy(0, type_bag);
        assert!(!is_raw_bag(type_bag) && !is_raw_bag(copied_bag));

        let set = set_mutable(0, 0, data_address("kCFTypeSetCallBacks"));
        set_add(set, string::make("alpha"));
        assert!(set_contains(set, string::make("alpha")));

        let heap = heap_create(0, 0, 0, 0);
        heap_add(heap, 50);
        heap_add(heap, 12);
        heap_add(heap, 30);
        assert_eq!(heap_min(heap), 12);
        heap_pop(heap);
        assert_eq!(heap_min(heap), 30);

        let root_context = CFTreeContext {
            info: 99,
            ..CFTreeContext::default()
        };
        let root = tree_create(0, &root_context);
        let child = tree_create(0, &root_context);
        tree_append(root, child);
        assert_eq!(tree_children(root), 1);
    }
}

#[own_test]
fn attributed_strings_character_sets_urls_and_dates_work() {
    init();
    let create_attr: unsafe extern "C" fn(usize, isize) -> usize = function("CFAttributedStringCreateMutable");
    let replace_string: unsafe extern "C" fn(usize, CFRange, usize) = function("CFAttributedStringReplaceString");
    let set_attr: unsafe extern "C" fn(usize, CFRange, usize, usize) = function("CFAttributedStringSetAttribute");
    let get_attr: unsafe extern "C" fn(usize, isize, usize, *mut CFRange) -> usize =
        function("CFAttributedStringGetAttribute");
    unsafe {
        let text = create_attr(0, 0);
        replace_string(text, CFRange { location: 0, length: 0 }, string::make("abcdef"));
        let color_key = string::make("color");
        set_attr(text, CFRange { location: 0, length: 6 }, color_key, string::make("red"));
        set_attr(
            text,
            CFRange { location: 2, length: 2 },
            color_key,
            string::make("blue"),
        );
        let mut effective = CFRange { location: 0, length: 0 };
        let mid = get_attr(text, 2, color_key, &mut effective);
        assert_eq!(string::get(mid), "blue");
        assert_eq!((effective.location, effective.length), (2, 2));
        let tail = get_attr(text, 4, color_key, &mut effective);
        assert_eq!(string::get(tail), "red");
        assert_eq!((effective.location, effective.length), (4, 2));
    }

    let charset_from_string: unsafe extern "C" fn(usize, usize) -> usize =
        function("CFCharacterSetCreateWithCharactersInString");
    let charset_has: unsafe extern "C" fn(usize, u16) -> bool = function("CFCharacterSetIsCharacterMember");
    unsafe {
        let charset = charset_from_string(0, string::make("xyz"));
        assert!(charset_has(charset, b'y' as u16));
        assert!(!charset_has(charset, b'a' as u16));
    }

    let url_create: unsafe extern "C" fn(usize, usize, usize) -> usize = function("CFURLCreateWithString");
    let url_host: unsafe extern "C" fn(usize) -> usize = function("CFURLCopyHostName");
    let url_port: unsafe extern "C" fn(usize) -> i32 = function("CFURLGetPortNumber");
    let url_file: unsafe extern "C" fn(usize, usize, isize, bool) -> usize = function("CFURLCreateWithFileSystemPath");
    let url_get_fs: unsafe extern "C" fn(usize, *mut u8) -> bool = function("CFURLGetFSRef");
    let url_from_fs: unsafe extern "C" fn(usize, *const u8) -> usize = function("CFURLCreateFromFSRef");
    let url_path: unsafe extern "C" fn(usize, isize) -> usize = function("CFURLCopyFileSystemPath");
    unsafe {
        let url = url_create(0, string::make("https://example.com:8443/path/file.txt?q=1"), 0);
        assert_eq!(string::get(url_host(url)), "example.com");
        assert_eq!(url_port(url), 8443);

        let file_url = url_file(0, string::make("/tmp/game_save.dat"), 0, false);
        let mut fs_ref = [0u8; FS_REF_BYTES];
        assert!(url_get_fs(file_url, fs_ref.as_mut_ptr()));
        let restored = url_from_fs(0, fs_ref.as_ptr());
        assert_eq!(string::get(url_path(restored, 0)), "/tmp/game_save.dat");
    }

    let gregorian_to_time: unsafe extern "C" fn(CFGregorianDate, usize) -> f64 =
        function("CFGregorianDateGetAbsoluteTime");
    let time_to_gregorian: unsafe extern "C" fn(f64, usize) -> CFGregorianDate =
        function("CFAbsoluteTimeGetGregorianDate");
    let add_units: unsafe extern "C" fn(f64, usize, CFGregorianUnits) -> f64 =
        function("CFAbsoluteTimeAddGregorianUnits");
    let cal_create: unsafe extern "C" fn(usize, usize) -> usize = function("CFCalendarCreateWithIdentifier");
    unsafe {
        let jan_first = CFGregorianDate {
            year: 2024,
            month: 1,
            day: 15,
            hour: 12,
            minute: 30,
            second: 0.0,
        };
        let timestamp = gregorian_to_time(jan_first, 0);
        let back = time_to_gregorian(timestamp, 0);
        assert_eq!(
            (back.year, back.month, back.day, back.hour, back.minute),
            (2024, 1, 15, 12, 30)
        );
        let next_day = add_units(
            timestamp,
            0,
            CFGregorianUnits {
                days: 2,
                ..CFGregorianUnits::default()
            },
        );
        assert_eq!(time_to_gregorian(next_day, 0).day, 17);

        let calendar = cal_create(0, data_word("kCFGregorianCalendar"));
        let composed = calendar_compose_values(calendar, "yMd", &[2025, 3, 9]).expect("compose date");
        let parts = calendar_decompose_values(calendar, composed, "yMd").expect("decompose date");
        assert_eq!(parts, vec![2025, 3, 9]);
    }
}

#[own_test]
fn plists_notifications_ports_run_loop_and_streams_work() {
    init();
    let dict_mutable: unsafe extern "C" fn(usize, isize, usize, usize) -> usize = function("CFDictionaryCreateMutable");
    let dict_set: unsafe extern "C" fn(usize, usize, usize) = function("CFDictionarySetValue");
    let dict_get: unsafe extern "C" fn(usize, usize) -> usize = function("CFDictionaryGetValue");
    let plist_to_data: unsafe extern "C" fn(usize, usize, isize, usize, *mut usize) -> usize =
        function("CFPropertyListCreateData");
    let plist_from_data: unsafe extern "C" fn(usize, usize, usize, *mut isize, *mut usize) -> usize =
        function("CFPropertyListCreateWithData");
    unsafe {
        let source = dict_mutable(
            0,
            0,
            data_address("kCFTypeDictionaryKeyCallBacks"),
            data_address("kCFTypeDictionaryValueCallBacks"),
        );
        dict_set(source, string::make("level"), string::make("castle"));
        for format in [XML_PLIST_FORMAT, BINARY_PLIST_FORMAT] {
            let mut error = 0usize;
            let bytes = plist_to_data(0, source, format, 0, &mut error);
            assert_ne!(bytes, 0);
            let mut detected = 0isize;
            let decoded = plist_from_data(0, bytes, 0, &mut detected, &mut error);
            assert_eq!(string::get(dict_get(decoded, string::make("level"))), "castle");
        }
    }

    let get_local_center: unsafe extern "C" fn() -> usize = function("CFNotificationCenterGetLocalCenter");
    let add_observer: unsafe extern "C" fn(
        usize,
        usize,
        extern "C" fn(usize, usize, usize, usize, usize),
        usize,
        usize,
        isize,
    ) = function("CFNotificationCenterAddObserver");
    let post_note: unsafe extern "C" fn(usize, usize, usize, usize, bool) =
        function("CFNotificationCenterPostNotification");
    let remove_observer: unsafe extern "C" fn(usize, usize, usize, usize) =
        function("CFNotificationCenterRemoveObserver");
    NOTIFICATION_HITS.store(0, Ordering::Relaxed);
    unsafe {
        let center = get_local_center();
        let name = string::make("com.test.cf.note");
        add_observer(center, 0x55, notification_callback, name, 0x99, 0);
        post_note(center, name, 0x99, 0, true);
        assert_eq!(NOTIFICATION_HITS.load(Ordering::Relaxed), 1);
        assert_eq!(LAST_NOTIFICATION_OBJECT.load(Ordering::Relaxed), 0x99);
        remove_observer(center, 0x55, name, 0x99);
        post_note(center, name, 0x99, 0, true);
        assert_eq!(NOTIFICATION_HITS.load(Ordering::Relaxed), 1);
    }

    let create_local_port: unsafe extern "C" fn(
        usize,
        usize,
        Option<extern "C" fn(usize, i32, usize, usize) -> usize>,
        *const CFPortContext,
        *mut bool,
    ) -> usize = function("CFMessagePortCreateLocal");
    let create_remote_port: unsafe extern "C" fn(usize, usize) -> usize = function("CFMessagePortCreateRemote");
    let send_request: unsafe extern "C" fn(usize, i32, usize, f64, f64, usize, *mut usize) -> i32 =
        function("CFMessagePortSendRequest");
    let invalidate_port: unsafe extern "C" fn(usize) = function("CFMessagePortInvalidate");
    MESSAGE_REPLY_CALLS.store(0, Ordering::Relaxed);
    unsafe {
        let port_name = string::make("com.test.cf.port");
        let context = CFPortContext::default();
        let mut should_free = false;
        let local = create_local_port(0, port_name, Some(local_port_callback), &context, &mut should_free);
        assert_ne!(local, 0);
        let remote = create_remote_port(0, port_name);
        assert_ne!(remote, 0);
        let mut reply = 0usize;
        let status = send_request(
            remote,
            7,
            data::make(b"hi"),
            1.0,
            1.0,
            data_word("kCFRunLoopDefaultMode"),
            &mut reply,
        );
        assert_eq!(status, 0);
        assert_eq!(MESSAGE_REPLY_CALLS.load(Ordering::Relaxed), 1);
        assert_eq!(data::bytes(reply), b"hi\x07");
        invalidate_port(local);
    }

    let bound_pair: unsafe extern "C" fn(usize, *mut usize, *mut usize, isize) = function("CFStreamCreateBoundPair");
    let read_open: unsafe extern "C" fn(usize) -> bool = function("CFReadStreamOpen");
    let write_open: unsafe extern "C" fn(usize) -> bool = function("CFWriteStreamOpen");
    let write_bytes: unsafe extern "C" fn(usize, *const u8, isize) -> isize = function("CFWriteStreamWrite");
    let read_bytes: unsafe extern "C" fn(usize, *mut u8, isize) -> isize = function("CFReadStreamRead");
    let write_mem: unsafe extern "C" fn(usize, usize) -> usize = function("CFWriteStreamCreateWithAllocatedBuffers");
    let write_prop: unsafe extern "C" fn(usize, usize) -> usize = function("CFWriteStreamCopyProperty");
    let write_close: unsafe extern "C" fn(usize) = function("CFWriteStreamClose");
    let read_error: unsafe extern "C" fn(usize) -> CFStreamError = function("CFReadStreamGetError");
    unsafe {
        let (mut reader, mut writer) = (0usize, 0usize);
        bound_pair(0, &mut reader, &mut writer, 256);
        assert!(read_open(reader));
        assert!(write_open(writer));
        assert_eq!(write_bytes(writer, b"bridge".as_ptr(), 6), 6);
        let mut received = [0u8; 6];
        assert_eq!(read_bytes(reader, received.as_mut_ptr(), 6), 6);
        assert_eq!(&received, b"bridge");
        let stream_error = read_error(reader);
        assert_eq!((stream_error.domain, stream_error.error), (0, 0));

        let memory_writer = write_mem(0, 0);
        assert!(write_open(memory_writer));
        assert_eq!(write_bytes(memory_writer, b"saved".as_ptr(), 5), 5);
        write_close(memory_writer);
        let written = write_prop(memory_writer, data_word("kCFStreamPropertyDataWritten"));
        assert_eq!(data::bytes(written), b"saved");
    }

    let source_create: unsafe extern "C" fn(usize, isize, *const super::CFRunLoopSourceContext) -> usize =
        function("CFRunLoopSourceCreate");
    let source_signal: unsafe extern "C" fn(usize) = function("CFRunLoopSourceSignal");
    let loop_current: unsafe extern "C" fn() -> usize = function("CFRunLoopGetCurrent");
    let loop_add_source: unsafe extern "C" fn(usize, usize, usize) = function("CFRunLoopAddSource");
    let loop_run_mode: unsafe extern "C" fn(usize, f64, bool) -> i32 = function("CFRunLoopRunInMode");
    SOURCE_PERFORM_HITS.store(0, Ordering::Relaxed);
    unsafe {
        let context = super::CFRunLoopSourceContext {
            perform: Some(source_perform_callback),
            ..super::CFRunLoopSourceContext::default()
        };
        let source = source_create(0, 0, &context);
        let current = loop_current();
        let mode = data_word("kCFRunLoopDefaultMode");
        loop_add_source(current, source, mode);
        source_signal(source);
        let _ = loop_run_mode(mode, 0.0, true);
        assert!(SOURCE_PERFORM_HITS.load(Ordering::Relaxed) >= 1);
    }

    if crate::loader::try_app_folder().is_none() {
        let folder = std::env::temp_dir().to_string_lossy().into_owned();
        crate::loader::set_guest32_app("", &folder);
    }
    let pref_set: unsafe extern "C" fn(usize, usize, usize) = function("CFPreferencesSetAppValue");
    let pref_copy: unsafe extern "C" fn(usize, usize) -> usize = function("CFPreferencesCopyAppValue");
    let sec_create: unsafe extern "C" fn(usize) -> usize = function("CFFileSecurityCreate");
    let sec_set_mode: unsafe extern "C" fn(usize, u16) -> bool = function("CFFileSecuritySetMode");
    let sec_get_mode: unsafe extern "C" fn(usize, *mut u16) -> bool = function("CFFileSecurityGetMode");
    let reg_value: unsafe extern "C" fn(usize, f64, usize, usize) -> isize = function("CFSocketRegisterValue");
    let copy_value: unsafe extern "C" fn(usize, f64, usize, *mut usize, *mut usize) -> isize =
        function("CFSocketCopyRegisteredValue");
    let socket_create: unsafe extern "C" fn(usize, i32, i32, i32, usize, usize, usize) -> usize =
        function("CFSocketCreate");
    let socket_set_address: unsafe extern "C" fn(usize, usize) -> isize = function("CFSocketSetAddress");
    unsafe {
        let app = data_word("kCFPreferencesCurrentApplication");
        let key = string::make("cf_test_pref");
        pref_set(key, string::make("enabled"), app);
        assert_eq!(string::get(pref_copy(key, app)), "enabled");

        let security = sec_create(0);
        assert!(sec_set_mode(security, 0o644));
        let mut mode = 0u16;
        assert!(sec_get_mode(security, &mut mode));
        assert_eq!(mode, 0o644);

        let socket_key = string::make("com.test.cf.service");
        assert_eq!(reg_value(0, 0.0, socket_key, string::make("ready")), 0);
        let (mut found, mut address) = (0usize, 0usize);
        assert_eq!(copy_value(0, 0.0, socket_key, &mut found, &mut address), 0);
        assert_eq!(string::get(found), "ready");

        let socket = socket_create(0, 2, 2, 0, 0, 0, 0);
        let remote_ipv4: [u8; 16] = [16, 2, 0x1F, 0x90, 8, 8, 8, 8, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_ne!(socket_set_address(socket, data::make(&remote_ipv4)), 0);
    }
}
