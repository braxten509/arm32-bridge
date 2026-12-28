//! Unit tests for Objective-C type encodings, ARM64 invocation calls, and argument retention.
//!
//! Run under `cargo test` for `crate::apple::core_data::invocation`. Uses `super::{call, encoding,
//! message, signature}` and `libc`.
//!
//! Main parts, in order: test struct fixtures (`Rect`, `Big`), `target` ABI callee, small-result
//! sign-extension test, and full ARM64 call / method-table / C-string retention test.

use std::ffi::CStr;
use std::sync::Arc;

use super::call::{call, place_result};
use super::encoding::{parse_signature, Type};
use super::message::{keep_argument, Invocation};
use super::signature::our_types;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
struct Big {
    first: u64,
    second: u64,
    third: u64,
}

/// Ten integers (two on the stack), a float, a `CGRect` in `d` registers, and a big struct by ref.
#[allow(clippy::too_many_arguments)]
extern "C" fn target(
    first: i64,
    second: i8,
    third: i32,
    fourth: i64,
    fifth: i64,
    sixth: i64,
    seventh: i64,
    eighth: i64,
    ninth: i64,
    tenth: i64,
    scale: f32,
    rect: Rect,
    big: Big,
) -> Rect {
    Rect {
        x: (first + second as i64 + third as i64 + fourth + fifth + sixth + seventh + eighth) as f64,
        y: (ninth * 1000 + tenth) as f64,
        w: scale as f64 + rect.x + rect.y + rect.w + rect.h,
        h: (big.first + big.second + big.third) as f64,
    }
}

#[own_test]
fn results_smaller_than_four_bytes_keep_their_sign() {
    let mut integer_results = [0u64; 2];
    let mut float_results = [0u64; 4];
    place_result(
        &Type::scalar(1, false, true),
        &[0xff],
        0,
        &mut integer_results,
        &mut float_results,
    );
    assert_eq!(integer_results[0], u64::from(u32::MAX), "(signed char)-1 comes back -1");
    place_result(
        &Type::scalar(2, false, true),
        &[0xff, 0xff],
        0,
        &mut integer_results,
        &mut float_results,
    );
    assert_eq!(integer_results[0], u64::from(u32::MAX), "(short)-1 comes back -1");
    place_result(
        &Type::scalar(1, false, false),
        &[0xff],
        0,
        &mut integer_results,
        &mut float_results,
    );
    assert_eq!(integer_results[0], 0xff, "(unsigned char)255 stays 255");
    place_result(
        &Type::scalar(2, false, false),
        &[0xff, 0xff],
        0,
        &mut integer_results,
        &mut float_results,
    );
    assert_eq!(integer_results[0], 0xffff, "(unsigned short)65535 stays 65535");
}

#[own_test]
fn invocations_follow_the_arm64_rules() {
    let signature = parse_signature(
        "{CGRect={CGPoint=dd}{CGSize=dd}}96q8c16i20q24q32q40q48q56q64q72f80{CGRect={CGPoint=dd}{CGSize=dd}}84{Big=QQQ}116",
    );
    assert_eq!(signature.parts.len(), 14);
    assert_eq!(signature.parts[0].1.floats, Some((4, 8)));
    assert_eq!(signature.parts[13].1.size, 24);
    let rect = Rect {
        x: 1.0,
        y: 2.0,
        w: 3.0,
        h: 4.5,
    };
    let big = Big {
        first: 10,
        second: 20,
        third: 30,
    };
    let raw = |bytes: &[u8]| bytes.to_vec();
    let values = vec![
        raw(&1i64.to_le_bytes()),
        raw(&(-2i8).to_le_bytes()),
        raw(&3i32.to_le_bytes()),
        raw(&4i64.to_le_bytes()),
        raw(&5i64.to_le_bytes()),
        raw(&6i64.to_le_bytes()),
        raw(&7i64.to_le_bytes()),
        raw(&8i64.to_le_bytes()),
        raw(&(-9i64).to_le_bytes()),
        raw(&11i64.to_le_bytes()),
        raw(&0.5f32.to_le_bytes()),
        unsafe { std::slice::from_raw_parts(&rect as *const Rect as *const u8, 32) }.to_vec(),
        unsafe { std::slice::from_raw_parts(&big as *const Big as *const u8, 24) }.to_vec(),
    ];
    let types: Vec<Type> = signature.parts[1..]
        .iter()
        .map(|(_, value_type)| value_type.clone())
        .collect();
    let mut result = vec![0u8; 32];
    call(target as usize, &types, &values, &signature.parts[0].1, &mut result);
    let got: Rect = unsafe { std::ptr::read_unaligned(result.as_ptr() as *const Rect) };
    assert_eq!(
        got,
        Rect {
            x: 32.0,
            y: -8989.0,
            w: 11.0,
            h: 60.0
        }
    );

    // Host method encodings generated from Rust signatures.
    let ours = our_types();
    assert_eq!(ours.exact.get(&("NSNumber", false, "boolValue")), Some(&"B@:"));
    assert_eq!(
        ours.exact.get(&("UIView", false, "setFrame:")),
        Some(&"v@:{CGRect={CGPoint=dd}{CGSize=dd}}")
    );
    // Only firmly typed selectors are emitted; shared loose helpers return `None`.
    let known = |class: &str, meta: bool, selector: &str| {
        ours.exact
            .get(&(class, meta, selector))
            .copied()
            .or_else(|| ours.by_selector.get(&(meta, selector)).copied().flatten())
    };
    assert!(
        matches!(known("NSNumber", false, "intValue"), None | Some("i@:")),
        "{:?}",
        known("NSNumber", false, "intValue")
    );
    assert!(
        matches!(known("UIView", false, "endEditing:"), None | Some("B@:B")),
        "{:?}",
        known("UIView", false, "endEditing:")
    );
    assert_eq!(known("NSOperation", false, "setCompletionBlock:"), Some("v@:@?"));
    assert_eq!(known("NSString", false, "initWithUTF8String:"), Some("@@:*"));
    assert_eq!(known("NSDate", false, "copyWithZone:"), Some("@@:^{_NSZone=}"));

    // `-retainArguments` copies C strings so caller buffers can disappear safely.
    let types = Arc::new(parse_signature("v@:*"));
    let mut caller = *b"hello\0";
    let mut state = Invocation {
        signature: 0,
        types,
        arguments: vec![vec![0; 8]; 3],
        result: vec![0; 16],
        retained: false,
        result_retained: false,
        copies: Vec::new(),
    };
    state.arguments[2][..8].copy_from_slice(&(caller.as_ptr() as usize).to_le_bytes());
    state.retained = true;
    keep_argument(&mut state, 2);
    caller[0] = b'X';
    let kept = usize::from_le_bytes(state.arguments[2][..8].try_into().unwrap());
    assert_ne!(kept, caller.as_ptr() as usize);
    assert_eq!(
        unsafe { CStr::from_ptr(kept as *const libc::c_char) }.to_str(),
        Ok("hello")
    );
}
