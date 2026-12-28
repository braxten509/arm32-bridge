//! Unit tests for guest-to-host message conversion and format argument parsing.
//!
//! Run by `cargo test` as a companion test module of `objects::convert`. Exercises AAPCS64
//! register placement, struct and float returns, `NSNotFound` translation, C strings and
//! out-parameters, opaque handles, counted object/`CGFloat` arrays, and variadic formats.
//! Uses `super::test_boundary`, `objects::encoding`, and `objects::selectors`.
//!
//! Main parts, in order: register/return conversion tests, `NSNotFound` and pointer/array tests,
//! and variadic/positional format tests.

use super::super::encoding::Signature;
use super::super::selectors::{FrameworkSelectors, IdArrays, Varargs};
use super::format::{format_kinds, FormatArg};
use super::test_boundary::{float_bits, plain_options, words, FakeBoundary, BASE, HOST_ID, HOST_SEL};
use super::{finish_host_call, prepare_host_call, Boundary, HostCallOptions, HostRet};

#[own_test]
fn guest_arguments_land_in_aapcs64_registers() {
    let mut boundary = FakeBoundary::new();
    // -[UIView initWithFrame:]: self, _cmd, CGRect (floats) -> x0, x1, d0-d3 as doubles.
    let signature = Signature::parse("@@:{CGRect={CGPoint=ff}{CGSize=ff}}").unwrap();
    let input = [
        0x100,
        0x200,
        float_bits(1.5),
        float_bits(2.0),
        float_bits(320.0),
        float_bits(480.0),
    ];
    let call = prepare_host_call(&signature, plain_options(), &words(&input), &mut boundary).unwrap();
    assert_eq!(
        &call.args.x[..2],
        &[(HOST_ID + 0x100) as u64, (HOST_SEL + 0x200) as u64]
    );
    let doubles: Vec<f64> = call.args.d[..4].iter().map(|bits| f64::from_bits(*bits)).collect();
    assert_eq!(doubles, [1.5, 2.0, 320.0, 480.0]);
    // Integers and doubles use separate register files; a double spans two guest words.
    let signature = Signature::parse("v@:ciqd").unwrap();
    let input = [0x100, 0x200, 1, (-5i32) as u32, 7, 0, 0, 0x4000_0000];
    let call = prepare_host_call(&signature, plain_options(), &words(&input), &mut boundary).unwrap();
    assert_eq!(call.args.x[2], 1);
    assert_eq!(call.args.x[3] as i64, -5);
    assert_eq!(call.args.x[4], 7);
    assert_eq!(f64::from_bits(call.args.d[0]), 2.0);
    // A scalar 'f' is CGFloat (double) unless the row marks it as a real float.
    let signature = Signature::parse("@@:f").unwrap();
    let input = [0x100, 0x200, float_bits(0.25)];
    let cgfloat_call = prepare_host_call(&signature, plain_options(), &words(&input), &mut boundary).unwrap();
    assert_eq!(f64::from_bits(cgfloat_call.args.d[0]), 0.25);
    let real_call = prepare_host_call(
        &signature,
        HostCallOptions {
            real_float: true,
            ..plain_options()
        },
        &words(&input),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(real_call.args.d[0], u64::from(float_bits(0.25)));
}

#[own_test]
fn struct_returns_and_float_returns_convert_back() {
    let mut boundary = FakeBoundary::new();
    // -[UIView frame]: guest stret pointer in r0, host HFA in d0-d3.
    let signature = Signature::parse("{CGRect={CGPoint=ff}{CGSize=ff}}@:").unwrap();
    let output = boundary.alloc(16);
    let input = [output, 0x100, 0x200];
    let call = prepare_host_call(&signature, plain_options(), &words(&input), &mut boundary).unwrap();
    assert_eq!(call.args.x[0], (HOST_ID + 0x100) as u64);
    let host_result = HostRet {
        x: [0; 2],
        d: [1.0f64.to_bits(), 2.0f64.to_bits(), 3.0f64.to_bits(), 4.0f64.to_bits()],
    };
    let guest_result = finish_host_call(call, &host_result, &mut boundary).unwrap();
    assert_eq!(guest_result.r0, output);
    let floats: Vec<f32> = boundary
        .get(output, 16)
        .chunks(4)
        .map(|chunk| f32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(floats, [1.0, 2.0, 3.0, 4.0]);
    // NSRange is two NSUIntegers: x0/x1 on the host, 8 guest bytes via stret.
    let signature = Signature::parse("{_NSRange=II}@:@").unwrap();
    let output = boundary.alloc(8);
    let call = prepare_host_call(&signature, plain_options(), &words(&[output, 1, 2, 3]), &mut boundary).unwrap();
    let guest_result = finish_host_call(call, &HostRet { x: [5, 9], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(
        (guest_result.r0, boundary.get(output, 8)),
        (output, [5, 0, 0, 0, 9, 0, 0, 0].to_vec())
    );
    // Float returns: both a host float (s0, upper bits zero) and a host CGFloat (d0) arrive.
    let signature = Signature::parse("f@:").unwrap();
    for float_register in [u64::from(float_bits(0.5)), 0.5f64.to_bits()] {
        let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2]), &mut boundary).unwrap();
        let guest_result = finish_host_call(
            call,
            &HostRet {
                x: [0; 2],
                d: [float_register, 0, 0, 0],
            },
            &mut boundary,
        )
        .unwrap();
        assert_eq!(f32::from_bits(guest_result.r0), 0.5);
    }
    // A double returns in r0:r1, and an id is mapped.
    let signature = Signature::parse("d@:").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [0; 2],
            d: [2.5f64.to_bits(), 0, 0, 0],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(
        f64::from_bits(u64::from(guest_result.r0) | u64::from(guest_result.r1) << 32),
        2.5
    );
    let signature = Signature::parse("@@:").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [(HOST_ID + 0x4444) as u64, 0],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(guest_result.r0, 0x4444);
}

/// Verifies `NSNotFound` translates between `i32::MAX` and `i64::MAX` only where meaningful.
///
/// Applies to `not-found` rows (such as `indexOfObject:`) and `NSRange` locations; ordinary
/// numbers and range lengths pass through unchanged.
#[own_test]
fn not_found_reaches_32_bit_games_as_their_own() {
    let mut boundary = FakeBoundary::new();
    let not_found = isize::MAX as u64;
    let index_options = HostCallOptions {
        not_found: true,
        ..plain_options()
    };
    let signature = Signature::parse("I@:@").unwrap();
    let call = prepare_host_call(&signature, index_options, &words(&[1, 2, 3]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [not_found, 0],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(guest_result.r0, 0x7fff_ffff, "an index result");
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2, 3]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [not_found, 0],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(
        guest_result.r0,
        u32::MAX,
        "an ordinary number is cut to its low half, as on Apple"
    );
    let signature = Signature::parse("{_NSRange=II}@:@").unwrap();
    let output = boundary.alloc(8);
    let call = prepare_host_call(&signature, plain_options(), &words(&[output, 1, 2, 3]), &mut boundary).unwrap();
    finish_host_call(
        call,
        &HostRet {
            x: [not_found, not_found],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(
        boundary.get(output, 8),
        [0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff, 0xff].to_vec(),
        "the location only"
    );
    // The game's NSNotFound as a range location maps to the host's; other numbers stay as given.
    let signature = Signature::parse("v@:{_NSRange=II}i").unwrap();
    let call = prepare_host_call(
        &signature,
        plain_options(),
        &words(&[1, 2, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(&call.args.x[2..5], &[not_found, 0x7fff_ffff, 0x7fff_ffff]);
}

#[own_test]
fn cstring_and_out_parameters_cross_into_guest_memory() {
    let mut boundary = FakeBoundary::new();
    // UTF8String: the host's bytes are copied into guest memory.
    let text = std::ffi::CString::new("héllo").unwrap();
    let signature = Signature::parse("r*@:").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [text.as_ptr() as u64, 0],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(boundary.get(guest_result.r0, 7), text.as_bytes_with_nul());
    // A guest C string argument is passed as its host address.
    boundary.put(BASE + 0x100, b"abc\0");
    let signature = Signature::parse("@@:r*").unwrap();
    let call = prepare_host_call(
        &signature,
        plain_options(),
        &words(&[1, 2, BASE + 0x100]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(call.args.x[2] as usize, boundary.host_address(BASE + 0x100));
    // NSError **: untouched slots keep their guest value; written ids map back to 4 bytes.
    let slot = BASE + 0x200;
    boundary.put(slot, &0xdead_beefu32.to_le_bytes());
    let signature = Signature::parse("c@:@^@").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2, 3, slot]), &mut boundary).unwrap();
    let temporary = call.args.x[3] as *mut u64;
    assert_ne!(unsafe { *temporary }, 0xdead_beef, "the slot is not read");
    finish_host_call(call, &HostRet { x: [0, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(
        boundary.get(slot, 4),
        0xdead_beefu32.to_le_bytes().to_vec(),
        "not set by the host: left alone"
    );
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2, 3, slot]), &mut boundary).unwrap();
    let temporary = call.args.x[3] as *mut u64;
    unsafe { *temporary = (HOST_ID + 0x5150) as u64 };
    let guest_result = finish_host_call(call, &HostRet { x: [1, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(
        (guest_result.r0, boundary.get(slot, 4)),
        (1, 0x5150u32.to_le_bytes().to_vec())
    );
    // NSInteger *: an 8-byte temporary with the low half written back.
    let signature = Signature::parse("c@:^i").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2, slot]), &mut boundary).unwrap();
    unsafe { *(call.args.x[2] as *mut i64) = -42 };
    finish_host_call(call, &HostRet { x: [1, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(boundary.get(slot, 4), (-42i32).to_le_bytes().to_vec());
}

#[own_test]
fn opaque_host_pointers_cross_as_guest_words_both_ways() {
    let mut boundary = FakeBoundary::new();
    // -[UIImage CGImage] returns a host pointer outside guest memory as an opaque handle word.
    let image = 0x7_1234_5670usize;
    let signature = Signature::parse("^{CGImage=}@:").unwrap();
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2]), &mut boundary).unwrap();
    let guest_result = finish_host_call(
        call,
        &HostRet {
            x: [image as u64, 0],
            d: [0; 4],
        },
        &mut boundary,
    )
    .unwrap();
    assert_eq!(boundary.opaque_to_host(guest_result.r0), Some(image));
    let signature = Signature::parse("@@:^{CGImage=}").unwrap();
    let call = prepare_host_call(
        &signature,
        plain_options(),
        &words(&[1, 2, guest_result.r0]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(call.args.x[2] as usize, image);
    // A pointer inside guest memory stays a guest address.
    let call = prepare_host_call(&signature, plain_options(), &words(&[1, 2, BASE + 0x40]), &mut boundary).unwrap();
    assert_eq!(call.args.x[2] as usize, boundary.host_address(BASE + 0x40));
}

#[own_test]
fn counted_id_arrays_and_fast_enumeration() {
    let mut boundary = FakeBoundary::new();
    // +arrayWithObjects:count: reads `count` ids from the pointer.
    let list = BASE + 0x300;
    boundary.put(
        list,
        &[0x11u32.to_le_bytes(), 0x22u32.to_le_bytes(), 0x33u32.to_le_bytes()].concat(),
    );
    let signature = Signature::parse("@@:^@I").unwrap();
    let options = HostCallOptions {
        arrays: IdArrays::In,
        ..plain_options()
    };
    let call = prepare_host_call(&signature, options, &words(&[1, 2, list, 3]), &mut boundary).unwrap();
    let ids = unsafe { std::slice::from_raw_parts(call.args.x[2] as *const u64, 3) };
    assert_eq!(
        ids,
        [
            (HOST_ID + 0x11) as u64,
            (HOST_ID + 0x22) as u64,
            (HOST_ID + 0x33) as u64
        ]
    );
    assert_eq!(call.args.x[3], 3);

    // -countByEnumeratingWithState:objects:count: maps itemsPtr and mutationsPtr back to guest.
    let (state, buffer) = (BASE + 0x400, BASE + 0x500);
    boundary.put(buffer, &[0xee; 16 * 4]);
    let signature = Signature::parse("I@:^{NSFastEnumerationState=I^@^I[5I]}^@I").unwrap();
    let options = HostCallOptions {
        arrays: IdArrays::Out,
        ..plain_options()
    };
    let call = prepare_host_call(&signature, options, &words(&[1, 2, state, buffer, 16]), &mut boundary).unwrap();
    let host_state = call.args.x[2] as *mut u64;
    let host_buffer = call.args.x[3] as *mut u64;
    unsafe {
        *host_buffer.add(15) = (HOST_ID + 0x99) as u64;
        *host_buffer = (HOST_ID + 0x44) as u64;
        *host_state = 16;
        *host_state.add(1) = host_buffer as u64;
        *host_state.add(2) = host_state.add(3) as u64;
    }
    let guest_result = finish_host_call(call, &HostRet { x: [16, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(guest_result.r0, 16);
    assert_eq!(boundary.get(buffer, 4), 0x44u32.to_le_bytes());
    assert_eq!(boundary.get(buffer + 60, 4), 0x99u32.to_le_bytes());
    let fields: Vec<u32> = boundary
        .get(state, 12)
        .chunks(4)
        .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(fields, [16, buffer, state + 12]);
}

/// Verifies `-getObjects:range:` sizes its output id array from the `NSRange` length field.
#[own_test]
fn apple_id_arrays_counted_by_range_length() {
    let mut boundary = FakeBoundary::new();
    let row = FrameworkSelectors::builtin()
        .get("getObjects:range:")
        .expect("a getObjects:range: row");
    let options = HostCallOptions {
        arrays: row.arrays,
        ..plain_options()
    };
    let buffer = BASE + 0x600;
    boundary.put(buffer, &[0xee; 3 * 4]);
    let call = prepare_host_call(&row.signature, options, &words(&[1, 2, buffer, 4, 3]), &mut boundary).unwrap();
    assert_eq!(call.out_counts(), [3], "room for the range's 3 ids");
    let host_buffer = call.args.x[2] as *mut u64;
    unsafe {
        for (i, id) in [0x51u32, 0x52, 0x53].iter().enumerate() {
            *host_buffer.add(i) = (HOST_ID + *id as usize) as u64;
        }
    }
    finish_host_call(call, &HostRet { x: [0, 0], d: [0; 4] }, &mut boundary).unwrap();
    let ids: Vec<u32> = boundary
        .get(buffer, 12)
        .chunks(4)
        .map(|chunk| u32::from_le_bytes(chunk.try_into().unwrap()))
        .collect();
    assert_eq!(ids, [0x51, 0x52, 0x53]);
}

/// Verifies `CGFloat` input and counted-output arrays cross as host doubles while C `float *` stays 4 bytes.
#[own_test]
fn cgfloat_arrays_cross_as_doubles() {
    let mut boundary = FakeBoundary::new();
    let floats = |values: &[f32]| values.iter().flat_map(|item| item.to_le_bytes()).collect::<Vec<u8>>();
    let pattern = BASE + 0x300;
    boundary.put(pattern, &floats(&[4.0, 2.5]));
    let signature = Signature::parse("v@:^fif").unwrap();
    let options = HostCallOptions {
        arrays: IdArrays::In,
        ..plain_options()
    };
    let call = prepare_host_call(
        &signature,
        options,
        &words(&[1, 2, pattern, 2, 1.0f32.to_bits()]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(
        unsafe { std::slice::from_raw_parts(call.args.x[2] as *const f64, 2) },
        [4.0, 2.5]
    );

    let (output, count, phase) = (BASE + 0x400, BASE + 0x440, BASE + 0x450);
    boundary.put(output, &[0xee; 16]);
    let signature = Signature::parse("v@:^f^i^f").unwrap();
    let options = HostCallOptions {
        arrays: IdArrays::CountedOut,
        ..plain_options()
    };
    let call = prepare_host_call(
        &signature,
        options,
        &words(&[1, 2, output, count, phase]),
        &mut boundary,
    )
    .unwrap();
    unsafe {
        let host = call.args.x[2] as *mut f64;
        (*host, *host.add(1), *host.add(2)) = (3.0, 1.5, 9.0);
        *(call.args.x[3] as *mut i64) = 2;
        *(call.args.x[4] as *mut f64) = 0.5;
    }
    finish_host_call(call, &HostRet { x: [0, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(
        boundary.get(output, 12),
        [floats(&[3.0, 1.5]), vec![0xee; 4]].concat(),
        "two written, the third left alone"
    );
    assert_eq!(
        (boundary.get(count, 4), boundary.get(phase, 4)),
        (2i32.to_le_bytes().to_vec(), floats(&[0.5]))
    );

    let signature = Signature::parse("c@:^f").unwrap();
    let call = prepare_host_call(
        &signature,
        HostCallOptions {
            real_float: true,
            ..plain_options()
        },
        &words(&[1, 2, phase]),
        &mut boundary,
    )
    .unwrap();
    unsafe { *(call.args.x[2] as *mut f32) = 7.25 };
    finish_host_call(call, &HostRet { x: [1, 0], d: [0; 4] }, &mut boundary).unwrap();
    assert_eq!(boundary.get(phase, 4), floats(&[7.25]));
}

#[own_test]
fn variadic_arguments_go_to_stack_slots() {
    let mut boundary = FakeBoundary::new();
    boundary.texts.insert(0x300, "%d %@ %f %lld %s".into());
    let signature = Signature::parse("@@:@").unwrap();
    let double = 1.25f64.to_bits();
    let input = [
        1,
        2,
        0x300,
        (-3i32) as u32,
        0x400,
        double as u32,
        (double >> 32) as u32,
        9,
        0,
        BASE + 0x10,
    ];
    let call = prepare_host_call(
        &signature,
        HostCallOptions {
            varargs: Varargs::Format,
            ..plain_options()
        },
        &words(&input),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(call.args.x[2], (HOST_ID + 0x300) as u64);
    assert_eq!(call.args.stack[0] as i32, -3);
    assert_eq!(call.args.stack[1], (HOST_ID + 0x400) as u64);
    assert_eq!(f64::from_bits(call.args.stack[2]), 1.25);
    assert_eq!(call.args.stack[3], 9);
    assert_eq!(call.args.stack[4] as usize, boundary.host_address(BASE + 0x10));
    // A predicate format's %K is a key path object, like %@ (not an int).
    boundary.texts.insert(0x310, "%K == %@ AND %K > %d".into());
    let input = [1, 2, 0x310, 0x500, 0x510, 0x520, (-1i32) as u32];
    let call = prepare_host_call(
        &signature,
        HostCallOptions {
            varargs: Varargs::Format,
            ..plain_options()
        },
        &words(&input),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(
        call.args.stack[..3],
        [
            (HOST_ID + 0x500) as u64,
            (HOST_ID + 0x510) as u64,
            (HOST_ID + 0x520) as u64
        ]
    );
    assert_eq!(call.args.stack[3] as i32, -1);
    // Nil-ended object lists end with a 0 slot.
    let call = prepare_host_call(
        &signature,
        HostCallOptions {
            varargs: Varargs::NilList,
            ..plain_options()
        },
        &words(&[1, 2, 0x10, 0x20, 0x30, 0]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(call.args.stack, [(HOST_ID + 0x20) as u64, (HOST_ID + 0x30) as u64, 0]);
    // A nil first object terminates immediately without reading caller stack words.
    let call = prepare_host_call(
        &signature,
        HostCallOptions {
            varargs: Varargs::NilList,
            ..plain_options()
        },
        &words(&[1, 2, 0, 0x30, 0x40, 0]),
        &mut boundary,
    )
    .unwrap();
    assert_eq!(call.args.stack, Vec::<u64>::new());
}

/// Verifies positional format specifiers (`%2$@`) count arguments once by highest index.
#[own_test]
fn positional_format_arguments_are_counted_once() {
    assert_eq!(format_kinds("%1$@"), [FormatArg::Object]);
    assert_eq!(format_kinds("%2$d"), [FormatArg::Int, FormatArg::Int]);
    assert_eq!(format_kinds("%2$@ %1$d"), [FormatArg::Int, FormatArg::Object]);
    assert_eq!(format_kinds("%1$lld"), [FormatArg::Long]);
}
