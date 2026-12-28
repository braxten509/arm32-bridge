//! Unit tests for Phase 4B Foundation APIs and Phase 4A Codex review fixes.
//!
//! Run by `cargo test` as a companion module of `apple::core_data::files`. Exercises `NSInputStream`
//! and `NSOutputStream`, `NSFileManager` URL/link/equality helpers, `NSURL` resources and bookmarks,
//! `NSDate`, `NSCalendar`, `NSLocale`, formatters, `NSBundle`, and keyed archiver byte/class maps.
//!
//! Also exercises the Phase 4A Codex (`t4`) fixes: zeroing weak `NSHashTable`/`NSMapTable` slots,
//! multi-run `NSAttributedString` editing, aliasing `NSMutableData` replacement, and suspended
//! concurrent queue barriers.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader`.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

#[own_test]
fn streams_read_write_memory_buffer_and_files() {
    setup();
    let folder = std::env::temp_dir().join(format!("arm32_bridge_streams_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();

    let memory_out = runtime::send(runtime::class_named("NSOutputStream"), "outputStreamToMemory", &[]);
    assert_eq!(runtime::send(memory_out, "streamStatus", &[]), 0);
    runtime::send(memory_out, "open", &[]);
    assert_eq!(runtime::send(memory_out, "streamStatus", &[]), 2);
    let payload = b"hello stream!";
    let written = runtime::send(
        memory_out,
        "write:maxLength:",
        &[payload.as_ptr() as usize, payload.len()],
    ) as isize;
    assert_eq!(written, payload.len() as isize);
    let saved = runtime::send(
        memory_out,
        "propertyForKey:",
        &[string::make("kCFStreamPropertyDataWritten")],
    );
    assert_eq!(data::bytes(saved), payload);
    runtime::send(memory_out, "close", &[]);
    assert_eq!(runtime::send(memory_out, "streamStatus", &[]), 6);

    let mut fixed = [0u8; 5];
    let buffer_out = runtime::send(
        runtime::class_named("NSOutputStream"),
        "outputStreamToBuffer:capacity:",
        &[fixed.as_mut_ptr() as usize, fixed.len()],
    );
    runtime::send(buffer_out, "open", &[]);
    let partial = runtime::send(
        buffer_out,
        "write:maxLength:",
        &[payload.as_ptr() as usize, payload.len()],
    ) as isize;
    assert_eq!(partial, 5);
    assert_eq!(&fixed, b"hello");
    assert_eq!(runtime::send(buffer_out, "streamStatus", &[]), 5);

    let file_path = folder.join("sample.bin");
    let path_string = string::make(&file_path.to_string_lossy());
    let file_out = runtime::send(
        runtime::class_named("NSOutputStream"),
        "outputStreamToFileAtPath:append:",
        &[path_string, 0],
    );
    runtime::send(file_out, "open", &[]);
    runtime::send(
        file_out,
        "write:maxLength:",
        &[payload.as_ptr() as usize, payload.len()],
    );
    runtime::send(file_out, "close", &[]);

    let file_in = runtime::send(
        runtime::class_named("NSInputStream"),
        "inputStreamWithFileAtPath:",
        &[path_string],
    );
    runtime::send(
        file_in,
        "setProperty:forKey:",
        &[
            collections::number_int(6),
            string::make("kCFStreamPropertyFileCurrentOffset"),
        ],
    );
    runtime::send(file_in, "open", &[]);
    let mut read_back = [0u8; 16];
    let count = runtime::send(
        file_in,
        "read:maxLength:",
        &[read_back.as_mut_ptr() as usize, read_back.len()],
    ) as isize;
    assert_eq!(count, 7);
    assert_eq!(&read_back[..7], b"stream!");
    let eof = runtime::send(
        file_in,
        "read:maxLength:",
        &[read_back.as_mut_ptr() as usize, read_back.len()],
    ) as isize;
    assert_eq!(eof, 0);
    assert_eq!(runtime::send(file_in, "streamStatus", &[]), 5);
    runtime::send(file_in, "close", &[]);

    let _ = std::fs::remove_dir_all(&folder);
}

#[own_test]
fn file_manager_urls_calendar_locale_formatters_and_archiver() {
    setup();
    let folder = std::env::temp_dir().join(format!("arm32_bridge_phase4b_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    let first = folder.join("alpha.txt");
    let second = folder.join("beta.txt");
    std::fs::write(&first, b"same-content").unwrap();

    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    let first_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&first.to_string_lossy())],
    );
    let second_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&second.to_string_lossy())],
    );
    assert_ne!(
        runtime::send(manager, "copyItemAtURL:toURL:error:", &[first_url, second_url, 0]) & 0xFF,
        0
    );
    assert_ne!(
        runtime::send(
            manager,
            "contentsEqualAtPath:andPath:",
            &[
                string::make(&first.to_string_lossy()),
                string::make(&second.to_string_lossy()),
            ],
        ) & 0xFF,
        0
    );

    let mut size_value: Id = 0;
    assert_ne!(
        runtime::send(
            first_url,
            "getResourceValue:forKey:error:",
            &[
                (&mut size_value as *mut Id) as usize,
                string::make("NSURLFileSizeKey"),
                0,
            ],
        ) & 0xFF,
        0
    );
    assert_eq!(collections::number_as_i64(size_value), 12);
    let bookmark = runtime::send(
        first_url,
        "bookmarkDataWithOptions:includingResourceValuesForKeys:relativeToURL:error:",
        &[0, 0, 0, 0],
    );
    let resolved = runtime::send(
        runtime::class_named("NSURL"),
        "URLByResolvingBookmarkData:options:relativeToURL:bookmarkDataIsStale:error:",
        &[bookmark, 0, 0, 0, 0],
    );
    assert_eq!(
        string::get(runtime::send(resolved, "path", &[])),
        first.to_string_lossy()
    );

    let earlier = crate::apple::services::extras::date(100.0);
    let later = crate::apple::services::extras::date(200.0);
    assert_eq!(runtime::send(earlier, "earlierDate:", &[later]), earlier);
    assert_eq!(runtime::send(earlier, "laterDate:", &[later]), later);

    let calendar = runtime::send(runtime::class_named("NSCalendar"), "currentCalendar", &[]);
    let mut start_date: Id = 0;
    let mut interval: f64 = 0.0;
    let ok = runtime::send(
        calendar,
        "rangeOfUnit:startDate:interval:forDate:",
        &[
            1 << 4,
            (&mut start_date as *mut Id) as usize,
            (&mut interval as *mut f64) as usize,
            earlier,
        ],
    );
    assert_ne!(ok & 0xFF, 0);
    assert_eq!(interval, 86_400.0);

    let canonical = runtime::send(
        runtime::class_named("NSLocale"),
        "canonicalLocaleIdentifierFromString:",
        &[string::make("zh-hans-cn")],
    );
    assert_eq!(string::get(canonical), "zh-Hans-CN");
    assert_eq!(
        runtime::send(
            runtime::class_named("NSLocale"),
            "characterDirectionForLanguage:",
            &[string::make("ar")],
        ),
        2
    );

    let date_formatter = runtime::send(
        runtime::send(runtime::class_named("NSDateFormatter"), "alloc", &[]),
        "init",
        &[],
    );
    assert_eq!(
        runtime::send(runtime::class_named("NSDateFormatter"), "defaultFormatterBehavior", &[]),
        1040
    );
    let quarters = runtime::send(date_formatter, "shortQuarterSymbols", &[]);
    assert_eq!(collections::array_items(quarters).len(), 4);

    let number_formatter = runtime::send(
        runtime::send(runtime::class_named("NSNumberFormatter"), "alloc", &[]),
        "init",
        &[],
    );
    assert_eq!(string::get(runtime::send(number_formatter, "plusSign", &[])), "+");

    let storage = runtime::send(runtime::class_named("NSMutableData"), "data", &[]);
    let archiver = runtime::send(
        runtime::send(runtime::class_named("NSKeyedArchiver"), "alloc", &[]),
        "initForWritingWithMutableData:",
        &[storage],
    );
    let raw = [0xDEu8, 0xAD, 0xBE, 0xEF];
    runtime::send(
        archiver,
        "encodeBytes:length:forKey:",
        &[raw.as_ptr() as usize, raw.len(), string::make("raw")],
    );
    runtime::send(archiver, "finishEncoding", &[]);

    let unarchiver = runtime::send(
        runtime::send(runtime::class_named("NSKeyedUnarchiver"), "alloc", &[]),
        "initForReadingWithData:",
        &[storage],
    );
    let mut decoded_length: usize = 0;
    let decoded_pointer = runtime::send(
        unarchiver,
        "decodeBytesForKey:returnedLength:",
        &[string::make("raw"), (&mut decoded_length as *mut usize) as usize],
    ) as *const u8;
    assert_eq!(decoded_length, 4);
    assert_eq!(unsafe { std::slice::from_raw_parts(decoded_pointer, 4) }, &raw);

    let _ = std::fs::remove_dir_all(&folder);
}

#[own_test]
fn review_regressions_weak_tables_attributed_runs_and_barriers() {
    setup();
    let weak_table = runtime::send(runtime::class_named("NSHashTable"), "weakObjectsHashTable", &[]);
    let object = data::make(b"weak-target");
    runtime::send(weak_table, "addObject:", &[object]);
    assert_eq!(runtime::send(weak_table, "count", &[]), 1);
    counted::release(object);
    assert_eq!(runtime::send(weak_table, "count", &[]), 0);

    let weak_map = runtime::send(runtime::class_named("NSMapTable"), "weakToStrongObjectsMapTable", &[]);
    let weak_key = data::make(b"weak-key");
    runtime::send(weak_map, "setObject:forKey:", &[string::make("kept"), weak_key]);
    assert_eq!(runtime::send(weak_map, "count", &[]), 1);
    counted::release(weak_key);
    assert_eq!(runtime::send(weak_map, "count", &[]), 0);

    let font_key = string::make("NSFont");
    let plain_attributes = collections::dictionary_from(&[(font_key, string::make("Regular"))]);
    let bold_attributes = collections::dictionary_from(&[(font_key, string::make("Bold"))]);
    let mutable = runtime::send(
        runtime::send(runtime::class_named("NSMutableAttributedString"), "alloc", &[]),
        "initWithString:attributes:",
        &[string::make("ab"), plain_attributes],
    );
    let inserted = runtime::send(
        runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]),
        "initWithString:attributes:",
        &[string::make("XY"), bold_attributes],
    );
    runtime::send(mutable, "insertAttributedString:atIndex:", &[inserted, 1]);
    let mut run_range = string::Range { location: 0, length: 0 };
    let middle_font = runtime::send(
        mutable,
        "attribute:atIndex:effectiveRange:",
        &[font_key, 1, (&mut run_range as *mut string::Range) as usize],
    );
    assert_eq!(string::get(middle_font), "Bold");
    assert_eq!(run_range.location, 1);
    assert_eq!(run_range.length, 2);

    let mutable_data = runtime::send(
        runtime::class_named("NSMutableData"),
        "dataWithBytes:length:",
        &[b"ABCD".as_ptr() as usize, 4],
    );
    let self_pointer = runtime::send(mutable_data, "mutableBytes", &[]);
    runtime::send(mutable_data, "replaceBytesInRange:withBytes:", &[4, 4, self_pointer]);
    assert_eq!(data::bytes(mutable_data), b"ABCDABCD");

    static TRACE: AtomicUsize = AtomicUsize::new(0);
    extern "C" fn first_block(_block: *mut BlockHeader) {
        TRACE.store(1, Ordering::SeqCst);
    }
    extern "C" fn barrier_block(_block: *mut BlockHeader) {
        assert_eq!(TRACE.load(Ordering::SeqCst), 1);
        TRACE.store(2, Ordering::SeqCst);
    }
    extern "C" fn drain_block(_block: *mut BlockHeader) {}
    let first = BlockHeader {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: first_block as usize,
        descriptor: std::ptr::null(),
    };
    let barrier = BlockHeader {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: barrier_block as usize,
        descriptor: std::ptr::null(),
    };
    let drain = BlockHeader {
        isa: 0,
        flags: 1 << 28,
        reserved: 0,
        invoke: drain_block as usize,
        descriptor: std::ptr::null(),
    };
    let lookup_symbol = |name: &str| crate::loader::symbols::lookup(name).unwrap().0;
    let create: extern "C" fn(usize, usize) -> usize =
        unsafe { std::mem::transmute(lookup_symbol("_dispatch_queue_create")) };
    let suspend: extern "C" fn(usize) = unsafe { std::mem::transmute(lookup_symbol("_dispatch_suspend")) };
    let resume: extern "C" fn(usize) = unsafe { std::mem::transmute(lookup_symbol("_dispatch_resume")) };
    let run_async: extern "C" fn(usize, usize) = unsafe { std::mem::transmute(lookup_symbol("_dispatch_async")) };
    let barrier_async: extern "C" fn(usize, usize) =
        unsafe { std::mem::transmute(lookup_symbol("_dispatch_barrier_async")) };
    let barrier_sync: extern "C" fn(usize, usize) =
        unsafe { std::mem::transmute(lookup_symbol("_dispatch_barrier_sync")) };
    let queue = create(0, 1);
    let _suspending = crate::apple_system::mach::test_blocks::SUSPENDING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    suspend(queue);
    run_async(queue, (&first as *const BlockHeader) as usize);
    barrier_async(queue, (&barrier as *const BlockHeader) as usize);
    assert_eq!(TRACE.load(Ordering::SeqCst), 0);
    resume(queue);
    barrier_sync(queue, (&drain as *const BlockHeader) as usize);
    assert_eq!(TRACE.load(Ordering::SeqCst), 2);
}
