//! Unit tests for `Accelerate` (`vDSP`/`cblas`), BSD `qsort_r`, `OSAtomic64`, and 64-bit ObjC reflection.
//!
//! Run by `cargo test` as a companion module of `apple::core_data`. Exercises `vDSP_vadd`,
//! `vDSP_vsub`, `vDSP_dotpr`, `vDSP_fft_zrip`, `cblas_sgemm`, BSD `qsort_r` thunk ordering,
//! `OSAtomicCompareAndSwap64`, `NSStringFromRange`/`NSRangeFromString`, `CGAffineTransformFromString`,
//! `objc_getClassList`, `class_copyMethodList`, and `method_exchangeImplementations`.
//!
//! Uses `crate::loader::{run, symbols}`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::geometry::Transform`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Accelerate` math tests, POSIX/atomic tests, and 64-bit ObjC reflection tests.

use std::sync::atomic::AtomicI64;

use crate::apple::core_data::accelerate::SplitComplex;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::Transform;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::{run, symbols};

fn lookup_function<F>(name: &str) -> F {
    let (address, kind) = symbols::lookup(name).unwrap_or_else(|| panic!("missing symbol {name}"));
    assert_eq!(kind, symbols::Kind::Function, "{name} is not a function");
    unsafe { std::mem::transmute_copy(&address) }
}

#[own_test]
fn accelerate_vdsp_fft_and_cblas_sgemm_compute_expected_results() {
    run::setup();

    let vadd: extern "C" fn(*const f32, isize, *const f32, isize, *mut f32, isize, usize) =
        lookup_function("vDSP_vadd");
    let vsub: extern "C" fn(*const f32, isize, *const f32, isize, *mut f32, isize, usize) =
        lookup_function("vDSP_vsub");
    let dotpr: extern "C" fn(*const f32, isize, *const f32, isize, *mut f32, usize) = lookup_function("vDSP_dotpr");
    let first = [1.0f32, 2.0, 3.0, 4.0];
    let second = [10.0f32, 20.0, 30.0, 40.0];
    let mut output = [0.0f32; 4];

    vadd(first.as_ptr(), 1, second.as_ptr(), 1, output.as_mut_ptr(), 1, 4);
    assert_eq!(output, [11.0, 22.0, 33.0, 44.0]);

    // Apple vDSP_vsub(B, ib, A, ia, C, ic, n) computes A - B.
    vsub(first.as_ptr(), 1, second.as_ptr(), 1, output.as_mut_ptr(), 1, 4);
    assert_eq!(output, [9.0, 18.0, 27.0, 36.0]);

    let mut dot = 0.0f32;
    dotpr(first.as_ptr(), 1, second.as_ptr(), 1, &mut dot, 4);
    assert!((dot - 300.0).abs() < 1e-4, "dot={dot}");

    // Round-trip real FFT (forward then inverse scales by 2 * N = 16 for N = 8).
    let create_fft: extern "C" fn(usize, i32) -> usize = lookup_function("vDSP_create_fftsetup");
    let destroy_fft: extern "C" fn(usize) = lookup_function("vDSP_destroy_fftsetup");
    let fft_zrip: extern "C" fn(usize, *const SplitComplex, isize, usize, i32) = lookup_function("vDSP_fft_zrip");
    let setup = create_fft(3, 0);
    let mut real = [1.0f32, 3.0, 5.0, 7.0];
    let mut imaginary = [2.0f32, 4.0, 6.0, 8.0];
    let split = SplitComplex {
        real: real.as_mut_ptr(),
        imaginary: imaginary.as_mut_ptr(),
    };
    fft_zrip(setup, &split, 1, 3, 1);
    fft_zrip(setup, &split, 1, 3, -1);
    destroy_fft(setup);
    for (actual, expected) in real.iter().zip([16.0f32, 48.0, 80.0, 112.0]) {
        assert!((actual - expected).abs() < 1e-3, "real {actual} vs {expected}");
    }
    for (actual, expected) in imaginary.iter().zip([32.0f32, 64.0, 96.0, 128.0]) {
        assert!((actual - expected).abs() < 1e-3, "imag {actual} vs {expected}");
    }

    // Row-major 2x2 cblas_sgemm: [[1, 2], [3, 4]] * [[5, 6], [7, 8]] = [[19, 22], [43, 50]].
    let sgemm: extern "C" fn(i32, i32, i32, i32, i32, i32, f32, *const f32, i32, *const f32, i32, f32, *mut f32, i32) =
        lookup_function("cblas_sgemm");
    let left = [1.0f32, 2.0, 3.0, 4.0];
    let right = [5.0f32, 6.0, 7.0, 8.0];
    let mut product = [0.0f32; 4];
    sgemm(
        101,
        111,
        111,
        2,
        2,
        2,
        1.0,
        left.as_ptr(),
        2,
        right.as_ptr(),
        2,
        0.0,
        product.as_mut_ptr(),
        2,
    );
    assert_eq!(product, [19.0, 22.0, 43.0, 50.0]);
}

#[own_test]
fn bsd_reentrant_sort_atomics_and_darwin_suffix_lookup_match_apple() {
    run::setup();

    // BSD qsort_r passes (thunk, left, right) in that exact order.
    extern "C" fn compare_with_direction(thunk: usize, left: *const u8, right: *const u8) -> i32 {
        let descending = unsafe { *(thunk as *const bool) };
        let left_value = unsafe { *(left as *const i32) };
        let right_value = unsafe { *(right as *const i32) };
        if descending {
            right_value.cmp(&left_value) as i32
        } else {
            left_value.cmp(&right_value) as i32
        }
    }
    let reentrant_sort: extern "C" fn(*mut u8, usize, usize, usize, extern "C" fn(usize, *const u8, *const u8) -> i32) =
        lookup_function("qsort_r");
    let mut numbers = [3i32, 1, 4, 1, 5, 9, 2];
    let descending = true;
    reentrant_sort(
        numbers.as_mut_ptr().cast(),
        numbers.len(),
        std::mem::size_of::<i32>(),
        &descending as *const bool as usize,
        compare_with_direction,
    );
    assert_eq!(numbers, [9, 5, 4, 3, 2, 1, 1]);

    // OSAtomicCompareAndSwap64 updates matching value and rejects stale value.
    let cas64: extern "C" fn(i64, i64, *const AtomicI64) -> bool = lookup_function("OSAtomicCompareAndSwap64Barrier");
    let atomic = AtomicI64::new(100);
    assert!(!cas64(50, 200, &atomic));
    assert!(cas64(100, 200, &atomic));
    assert_eq!(atomic.load(std::sync::atomic::Ordering::SeqCst), 200);

    // Darwin compatibility suffixes resolve through symbols::lookup to their base implementation.
    assert!(symbols::lookup("_realpath$DARWIN_EXTSN").is_some());
    assert!(symbols::lookup("_strtod$UNIX2003").is_some());
    assert!(symbols::lookup("_environ").is_some());
    assert!(symbols::lookup("_optarg").is_some());

    // NSStringFromRange / NSRangeFromString and CGAffineTransform string round-trips.
    let string_from_range: extern "C" fn(Range) -> Id = lookup_function("NSStringFromRange");
    let range_from_string: extern "C" fn(Id) -> Range = lookup_function("NSRangeFromString");
    let range_text = string_from_range(Range {
        location: 7,
        length: 12,
    });
    assert_eq!(string::get(range_text), "{7, 12}");
    let parsed_range = range_from_string(range_text);
    assert_eq!((parsed_range.location, parsed_range.length), (7, 12));

    let string_from_transform: extern "C" fn(Transform) -> Id = lookup_function("NSStringFromCGAffineTransform");
    let transform_from_string: extern "C" fn(Id) -> Transform = lookup_function("CGAffineTransformFromString");
    let transform_text = string_from_transform(Transform {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 2.0,
        tx: 10.0,
        ty: 20.0,
    });
    let parsed_transform = transform_from_string(transform_text);
    assert_eq!(parsed_transform.d, 2.0);
    assert_eq!(parsed_transform.ty, 20.0);
}

#[own_test]
fn host_reflection_lists_classes_and_exchanges_method_implementations() {
    run::setup();

    let get_class_list: extern "C" fn(*mut Class, i32) -> i32 = lookup_function("objc_getClassList");
    let total = get_class_list(std::ptr::null_mut(), 0);
    assert!(total > 50, "expected > 50 ObjC classes, got {total}");
    let mut buffer = vec![0usize; total as usize];
    // Tests running alongside may add classes between the two calls; the count only grows.
    assert!(get_class_list(buffer.as_mut_ptr(), total) >= total);
    assert!(buffer.contains(&runtime::class_named("NSString")));

    extern "C" fn answer_first(_this: Id, _: Sel) -> usize {
        111
    }
    extern "C" fn answer_second(_this: Id, _: Sel) -> usize {
        222
    }
    let test_class = crate::apple::shared::object::define_class("Phase3SwizzleHostTest", "NSObject", 8);
    let add_method: extern "C" fn(Class, Sel, usize, *const libc::c_char) -> bool = lookup_function("class_addMethod");
    let first_selector = runtime::sel("phase3First");
    let second_selector = runtime::sel("phase3Second");
    assert!(add_method(
        test_class,
        first_selector,
        answer_first as usize,
        c"Q16@0:8".as_ptr()
    ));
    assert!(add_method(
        test_class,
        second_selector,
        answer_second as usize,
        c"Q16@0:8".as_ptr()
    ));

    let copy_methods: extern "C" fn(Class, *mut u32) -> *mut usize = lookup_function("class_copyMethodList");
    let mut method_count = 0u32;
    let method_list = copy_methods(test_class, &mut method_count);
    assert_eq!(method_count, 2);
    assert!(!method_list.is_null());
    unsafe { libc::free(method_list.cast()) };

    let get_method: extern "C" fn(Class, Sel) -> usize = lookup_function("class_getInstanceMethod");
    let exchange: extern "C" fn(usize, usize) = lookup_function("method_exchangeImplementations");
    let first_method = get_method(test_class, first_selector);
    let second_method = get_method(test_class, second_selector);
    let instance = runtime::alloc_instance(test_class);
    assert_eq!(runtime::send(instance, "phase3First", &[]), 111);
    assert_eq!(runtime::send(instance, "phase3Second", &[]), 222);

    exchange(first_method, second_method);
    assert_eq!(runtime::send(instance, "phase3First", &[]), 222);
    assert_eq!(runtime::send(instance, "phase3Second", &[]), 111);
}
