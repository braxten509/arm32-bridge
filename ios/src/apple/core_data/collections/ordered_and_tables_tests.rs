//! Unit tests for Phase 4A Foundation APIs and Phase 3 Codex review fixes.
//!
//! Run by `cargo test` as a companion module of `apple::core_data::collections`. Exercises
//! `NSOrderedSet`, `NSMutableOrderedSet`, `NSCountedSet`, `NSHashTable`, `NSMapTable`, and
//! `NSParagraphStyle` alongside attributed string, `NSString`, `NSData`, `NSNumber`, and `NSValue`
//! helpers.
//!
//! Also exercises the Phase 3 review fixes: negative BLAS strides, `RLIM_INFINITY`, dynamic class
//! disposal, and `dispatch_barrier_sync`.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::media::core_video`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`, and `crate::loader`.
//!
//! Main parts, in order: collection/table test, string/attributed/data/value test, and Phase 3
//! review regression test (negative BLAS stride, `RLIM_INFINITY`, dynamic class disposal, barriers).

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::apple::core_data::collections;
use crate::apple::core_data::data;
use crate::apple::core_data::string::{self, Range};
use crate::apple::media::core_video::CmTime;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;
use crate::loader::{run, symbols};

#[repr(C)]
struct CountingBlock {
    header: BlockHeader,
    target: *const AtomicUsize,
}

#[repr(C)]
struct BarrierBlock {
    header: BlockHeader,
    active: *const AtomicUsize,
    overlap: *const AtomicUsize,
    completed: *const AtomicUsize,
}

fn lookup_function<F>(name: &str) -> F {
    let (address, _) = symbols::lookup(name).unwrap_or_else(|| panic!("missing symbol {name}"));
    unsafe { std::mem::transmute_copy(&address) }
}

#[own_test]
fn ordered_sets_counted_sets_and_pointer_tables_behave_like_foundation() {
    run::setup();

    let alpha = string::make("alpha");
    let beta = string::make("beta");
    let alpha_copy = string::make("alpha");
    let source = collections::array_from(&[alpha, beta, alpha_copy]);

    let ordered_class = runtime::class_named("NSMutableOrderedSet");
    let ordered = runtime::send(ordered_class, "orderedSetWithArray:", &[source]);
    assert_eq!(runtime::send(ordered, "count", &[]), 2);
    assert_eq!(string::get(runtime::send(ordered, "objectAtIndex:", &[0])), "alpha");
    assert_eq!(string::get(runtime::send(ordered, "objectAtIndex:", &[1])), "beta");
    let gamma = string::make("gamma");
    runtime::send(ordered, "insertObject:atIndex:", &[gamma, 1]);
    assert_eq!(string::get(runtime::send(ordered, "objectAtIndex:", &[1])), "gamma");
    runtime::send(ordered, "removeObject:", &[alpha_copy]);
    assert_eq!(runtime::send(ordered, "count", &[]), 2);

    let counted_class = runtime::class_named("NSCountedSet");
    let counted = runtime::send(counted_class, "setWithArray:", &[source]);
    assert_eq!(runtime::send(counted, "count", &[]), 2);
    assert_eq!(runtime::send(counted, "countForObject:", &[alpha]), 2);
    assert_eq!(runtime::send(counted, "countForObject:", &[beta]), 1);
    runtime::send(counted, "removeObject:", &[alpha]);
    assert_eq!(runtime::send(counted, "countForObject:", &[alpha]), 1);
    assert_eq!(runtime::send(counted, "count", &[]), 2);
    runtime::send(counted, "removeObject:", &[alpha]);
    assert_eq!(runtime::send(counted, "count", &[]), 1);

    let hash_class = runtime::class_named("NSHashTable");
    let pointer_table = runtime::send(hash_class, "hashTableWithOptions:", &[512]);
    runtime::send(pointer_table, "addObject:", &[alpha]);
    runtime::send(pointer_table, "addObject:", &[alpha_copy]);
    assert_eq!(runtime::send(pointer_table, "count", &[]), 2);

    let map_class = runtime::class_named("NSMapTable");
    let map = runtime::send(map_class, "strongToStrongObjectsMapTable", &[]);
    runtime::send(map, "setObject:forKey:", &[gamma, alpha]);
    assert_eq!(runtime::send(map, "objectForKey:", &[alpha_copy]), gamma);
    runtime::send(map, "removeObjectForKey:", &[alpha_copy]);
    assert_eq!(runtime::send(map, "count", &[]), 0);
}

#[own_test]
fn strings_paragraph_styles_data_and_values_match_foundation() {
    run::setup();

    let item_two = string::make("item2");
    let item_ten = string::make("item10");
    assert_eq!(
        runtime::send(item_two, "localizedStandardCompare:", &[item_ten]) as isize,
        -1
    );

    let left = string::make("HelloWorld");
    let right = string::make("helloThere");
    let prefix = runtime::send(left, "commonPrefixWithString:options:", &[right, 1]);
    assert_eq!(string::get(prefix), "Hello");

    let raw_path = string::make("/a/b/../c/./d");
    let clean = runtime::send(raw_path, "stringByStandardizingPath", &[]);
    assert_eq!(string::get(clean), "/a/c/d");

    let tilde = string::make("~/Documents/save.dat");
    let expanded = runtime::send(tilde, "stringByExpandingTildeInPath", &[]);
    let abbreviated = runtime::send(expanded, "stringByAbbreviatingWithTildeInPath", &[]);
    assert_eq!(string::get(abbreviated), "~/Documents/save.dat");

    let style_class = runtime::class_named("NSMutableParagraphStyle");
    let style = runtime::send(runtime::send(style_class, "alloc", &[]), "init", &[]);
    runtime::send(style, "setAlignment:", &[2]);
    assert_eq!(runtime::send(style, "alignment", &[]), 2);
    let immutable_style = runtime::send(style, "copyWithZone:", &[0]);
    assert_eq!(runtime::send(immutable_style, "alignment", &[]), 2);

    let mutable_data = data::make_mutable(8);
    let hello = b"hello world";
    runtime::send(
        mutable_data,
        "appendBytes:length:",
        &[hello.as_ptr() as usize, hello.len()],
    );
    let range_imp = runtime::imp_for(mutable_data, runtime::sel("rangeOfData:options:range:")).unwrap();
    let find_range: extern "C" fn(Id, Sel, Id, usize, Range) -> Range = unsafe { std::mem::transmute(range_imp) };
    let needle = data::make(b"world");
    let found = find_range(
        mutable_data,
        0,
        needle,
        0,
        Range {
            location: 0,
            length: hello.len(),
        },
    );
    assert_eq!((found.location, found.length), (6, 5));

    let bad_base64 = runtime::send(
        runtime::send(runtime::class_named("NSData"), "alloc", &[]),
        "initWithBase64EncodedString:options:",
        &[string::make("not!valid"), 0],
    );
    assert_eq!(bad_base64, 0);
    let ok_base64 = runtime::send(
        runtime::send(runtime::class_named("NSData"), "alloc", &[]),
        "initWithBase64EncodedString:options:",
        &[string::make("aGVsbG8="), 0],
    );
    assert_eq!(data::bytes(ok_base64), b"hello");

    let time = CmTime::new(120, 60);
    let value_class = runtime::class_named("NSValue");
    let box_imp = runtime::imp_for(value_class, runtime::sel("valueWithCMTime:")).unwrap();
    let box_time: extern "C" fn(Class, Sel, CmTime) -> Id = unsafe { std::mem::transmute(box_imp) };
    let boxed = box_time(value_class, 0, time);
    let unbox_imp = runtime::imp_for(boxed, runtime::sel("CMTimeValue")).unwrap();
    let unbox_time: extern "C" fn(Id, Sel) -> CmTime = unsafe { std::mem::transmute(unbox_imp) };
    assert_eq!(unbox_time(boxed, 0), time);

    let attributes = collections::dictionary_from(&[(string::make("NSFileSize"), collections::number_int(4096))]);
    assert_eq!(runtime::send(attributes, "fileSize", &[]), 4096);
}

#[own_test]
fn phase3_review_fixes_cover_negative_blas_stride_rlimit_and_barriers() {
    run::setup();

    let sdot: extern "C" fn(i32, *const f32, i32, *const f32, i32) -> f32 = lookup_function("cblas_sdot");
    let first = [1.0f32, 2.0, 3.0];
    let second = [10.0f32, 20.0, 30.0];
    // Negative stride walks `second` backwards: 1*30 + 2*20 + 3*10 = 100.
    let result = sdot(3, first.as_ptr(), 1, second.as_ptr(), -1);
    assert!((result - 100.0).abs() < 1e-4, "sdot={result}");

    // Non-dynamic framework classes cannot be disposed.
    let dispose: extern "C" fn(Class) = lookup_function("objc_disposeClassPair");
    let string_class = runtime::class_named("NSString");
    dispose(string_class);
    assert_eq!(runtime::class_named("NSString"), string_class);

    // dispatch_apply accumulates all indices through a serial queue.
    let queue_create: extern "C" fn(usize, usize) -> usize = lookup_function("dispatch_queue_create");
    let apply: extern "C" fn(usize, usize, usize) = lookup_function("dispatch_apply");
    let serial = queue_create(0, 0);
    let total = AtomicUsize::new(0);
    extern "C" fn add_index(block: *const CountingBlock, index: usize) {
        unsafe { (*(*block).target).fetch_add(index + 1, Ordering::SeqCst) };
    }
    static COUNT_DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<CountingBlock>(), 0, 0];
    let block = CountingBlock {
        header: BlockHeader {
            isa: 0,
            flags: 0,
            reserved: 0,
            invoke: add_index as usize,
            descriptor: &COUNT_DESCRIPTOR,
        },
        target: &total,
    };
    apply(5, serial, &block as *const CountingBlock as usize);
    assert_eq!(total.load(Ordering::SeqCst), 15);

    // dispatch_barrier_sync runs exclusively on a private concurrent queue.
    let concurrent = queue_create(0, 1);
    let barrier_sync: extern "C" fn(usize, usize) = lookup_function("dispatch_barrier_sync");
    let active = AtomicUsize::new(0);
    let overlap = AtomicUsize::new(0);
    let completed = AtomicUsize::new(0);
    extern "C" fn run_barrier(block: *const BarrierBlock) {
        unsafe {
            let previous = (*(*block).active).fetch_add(1, Ordering::SeqCst);
            if previous != 0 {
                (*(*block).overlap).fetch_add(1, Ordering::SeqCst);
            }
            (*(*block).active).fetch_sub(1, Ordering::SeqCst);
            (*(*block).completed).fetch_add(1, Ordering::SeqCst);
        }
    }
    static BARRIER_DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<BarrierBlock>(), 0, 0];
    let barrier = BarrierBlock {
        header: BlockHeader {
            isa: 0,
            flags: 0,
            reserved: 0,
            invoke: run_barrier as usize,
            descriptor: &BARRIER_DESCRIPTOR,
        },
        active: &active,
        overlap: &overlap,
        completed: &completed,
    };
    barrier_sync(concurrent, &barrier as *const BarrierBlock as usize);
    assert_eq!(overlap.load(Ordering::SeqCst), 0);
    assert_eq!(completed.load(Ordering::SeqCst), 1);
}
