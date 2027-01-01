//! `ecvt`, `fcvt` and `gcvt`: the oldest way in C to turn a number into its digits.
//!
//! Used by `super::register`. Uses `crate::loader::symbols` and the host's `snprintf`.
//!
//! Main parts, in order: `register`, the shared digits, and the three entry points.

use std::cell::RefCell;
use std::ffi::CString;

use libc::c_char;

use crate::apple_system::threads::lasting::Lasting;
use crate::loader::symbols::Registry;

/// The most digits given: a `double` has none but zeros after them.
const MOST_DIGITS: i32 = 1100;
/// Where the point is said to be in a number that is infinite or not a number.
const NO_POINT: i32 = 9999;

pub(super) fn register(registry: &mut Registry) {
    registry.function("ecvt", digits_in_all as usize);
    registry.function("fcvt", digits_after_point as usize);
    registry.function("gcvt", shortest_text as usize);
}

/// Text that stays until the same thread asks for the next.
fn kept(text: String) -> *const c_char {
    static LAST: Lasting<RefCell<CString>> = Lasting::new();
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        *last = CString::new(text).unwrap_or_default();
        last.as_ptr()
    })
}

unsafe fn note(value: f64, point: *mut i32, sign: *mut i32) -> Option<*const c_char> {
    *sign = i32::from(value.is_sign_negative() && !value.is_nan());
    if value.is_finite() {
        return None;
    }
    *point = NO_POINT;
    Some(kept(if value.is_nan() { "nan" } else { "inf" }.to_string()))
}

unsafe extern "C" fn digits_in_all(value: f64, count: i32, point: *mut i32, sign: *mut i32) -> *const c_char {
    if let Some(text) = note(value, point, sign) {
        return text;
    }
    let count = count.clamp(0, MOST_DIGITS) as usize;
    let text = format!("{:.*e}", count.max(1) - 1, value.abs());
    let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
    *point = if value == 0.0 {
        1
    } else {
        power.parse().unwrap_or(0) + 1
    };
    kept(digits.replace('.', "")[..count].to_string())
}

unsafe extern "C" fn digits_after_point(value: f64, count: i32, point: *mut i32, sign: *mut i32) -> *const c_char {
    if let Some(text) = note(value, point, sign) {
        return text;
    }
    if count < 0 {
        return digits_before_point(value.abs(), count.unsigned_abs() as i32, point);
    }
    let count = count.min(MOST_DIGITS) as usize;
    let digits = format!("{:.*}", count, value.abs()).replace('.', "");
    let whole = digits.len() - count;
    let leading = digits.len() - digits.trim_start_matches('0').len();
    if leading == digits.len() {
        // Nothing is left of the number: only zeros after the point.
        *point = if value == 0.0 { 0 } else { -(count as i32) };
        return kept(if value == 0.0 { "0".repeat(count) } else { String::new() });
    }
    *point = whole as i32 - leading as i32;
    kept(digits[leading..].to_string())
}

/// `fcvt` with fewer than no digits after the point: the last `left_out` before it are rounded away.
unsafe fn digits_before_point(value: f64, left_out: i32, point: *mut i32) -> *const c_char {
    let whole = format!("{value:.0}").len() as i32;
    let kept_digits = whole - left_out;
    if value < 1.0 || kept_digits <= 0 {
        *point = left_out.min(MOST_DIGITS);
        return kept(String::new());
    }
    let text = format!("{:.*e}", kept_digits as usize - 1, value);
    let (digits, power) = text.split_once('e').unwrap_or((&text, "0"));
    *point = power.parse().unwrap_or(0) + 1;
    kept(digits.replace('.', ""))
}

unsafe extern "C" fn shortest_text(value: f64, count: i32, out: *mut c_char) -> *mut c_char {
    let count = count.clamp(1, MOST_DIGITS);
    let mut text = [0u8; MOST_DIGITS as usize + 16];
    libc::snprintf(text.as_mut_ptr().cast(), text.len(), c"%.*g".as_ptr(), count, value);
    libc::strcpy(out, text.as_ptr().cast())
}
