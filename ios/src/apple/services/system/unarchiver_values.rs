//! Numbers, bytes and places read from a keyed archive.
//!
//! Used by `super` (the unarchiver), which registers these as its methods. Uses `super`'s entries and
//! `crate::apple::graphics::geometry` for points, sizes and rectangles written as text.
//!
//! Main parts, in order: `scalar_entry`, places, numbers, and bytes, which live as long as the reader.

use super::{
    decode_object_for_key, entry_integer, entry_real, fail_read, followed, guard, key_entry, state_of, Reader,
};
use crate::apple::core_data::{data, plist::Value, string};
use crate::apple::graphics::geometry::{numbers, Point, Rect, Size};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

fn scalar_entry(this: Id, key: Id) -> Option<Value> {
    let value = key_entry(this, key)?;
    if matches!(
        value,
        Value::Integer(_) | Value::Unsigned(_) | Value::Real(_) | Value::Bool(_)
    ) || !super::super::secure_archives::requires_secure_coding(this)
    {
        Some(value)
    } else {
        fail_read(this, "The encoded value is not a number.");
        None
    }
}

pub(super) extern "C" fn decode_point_for_key(this: Id, selector: Sel, key: Id) -> Point {
    let [x, y] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Point { x, y }
}

pub(super) extern "C" fn decode_size_for_key(this: Id, selector: Sel, key: Id) -> Size {
    let [width, height] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Size { width, height }
}

pub(super) extern "C" fn decode_rect_for_key(this: Id, selector: Sel, key: Id) -> Rect {
    let [x, y, width, height] = numbers(&string::get(decode_object_for_key(this, selector, key)));
    Rect::new(x, y, width, height)
}

pub(super) extern "C" fn decode_bool(this: Id, _: Sel, key: Id) -> bool {
    entry_integer(scalar_entry(this, key)) != 0
}

pub(super) extern "C" fn decode_int32(this: Id, _: Sel, key: Id) -> i32 {
    entry_integer(scalar_entry(this, key)) as i32
}

pub(super) extern "C" fn decode_int64(this: Id, _: Sel, key: Id) -> i64 {
    entry_integer(scalar_entry(this, key))
}

pub(super) extern "C" fn decode_float(this: Id, _: Sel, key: Id) -> f32 {
    entry_real(scalar_entry(this, key)) as f32
}

pub(super) extern "C" fn decode_double(this: Id, _: Sel, key: Id) -> f64 {
    entry_real(scalar_entry(this, key))
}

pub(super) extern "C" fn decode_bytes_for_key(this: Id, _: Sel, key: Id, returned_length: *mut usize) -> *const u8 {
    match key_entry(this, key).and_then(|entry| followed(this, entry)) {
        Some(Value::Data(bytes)) => {
            if !returned_length.is_null() {
                unsafe { *returned_length = bytes.len() };
            }
            if bytes.is_empty() {
                return std::ptr::null();
            }
            let holder = data::make(&bytes);
            if let Some(state) = state_of::<Reader>(this) {
                guard(state).kept_bytes.push(holder);
            } else {
                counted::autorelease(holder);
            }
            runtime::send(holder, "bytes", &[]) as *const u8
        }
        _ => {
            if !returned_length.is_null() {
                unsafe { *returned_length = 0 };
            }
            std::ptr::null()
        }
    }
}
