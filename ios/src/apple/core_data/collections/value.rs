//! `NSValue` boxing for raw pointers, CoreGraphics/CoreAnimation structs, ranges, and typed bytes.
//!
//! Used by `super::register`, Key-Value Coding (`apple::shared::object::coding`), and keyed
//! archiving (`apple::services::system`) via `value_with`, `value_with_bytes`, `value_struct`,
//! and the exported Objective-C struct type-encoding constants.
//!
//! Uses `super::return_self_copy`, `crate::apple::core_data::string`,
//! `crate::apple::services::system`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: layout/type-encoding constants, `Boxed` struct payload, public value
//! constructors/readers, sibling `register_methods`, and Objective-C `NSValue` methods.

use std::ffi::{c_char, CString};

use super::{return_self_copy, PAYLOAD_OFFSET, SECOND_WORD_OFFSET};
use crate::apple::core_data::data;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform, Transform3D};
use crate::apple::media::core_video::{CmTime, CmTimeRange};
use crate::apple::services::system;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

pub const POINT_TYPE: &str = "{CGPoint=dd}";
pub const SIZE_TYPE: &str = "{CGSize=dd}";
pub const RECT_TYPE: &str = "{CGRect={CGPoint=dd}{CGSize=dd}}";
pub const TRANSFORM_TYPE: &str = "{CGAffineTransform=dddddd}";
pub const THREE_DIMENSIONAL_TRANSFORM_TYPE: &str = "{CATransform3D=dddddddddddddddd}";
pub const RANGE_TYPE: &str = "{_NSRange=QQ}";
const EDGE_INSETS_TYPE: &str = "{UIEdgeInsets=dddd}";
const DIRECTIONAL_TYPE: &str = "{NSDirectionalEdgeInsets=dddd}";
const OFFSET_TYPE: &str = "{UIOffset=dd}";
const TIME_TYPE: &str = "{?=qiIq}";
const TIME_RANGE_TYPE: &str = "{?={?=qiIq}{?=qiIq}}";
const TIME_MAPPING_TYPE: &str = "{?={?={?=qiIq}{?=qiIq}}{?={?=qiIq}{?=qiIq}}}";
const COORDINATE_TYPE: &str = "{CLLocationCoordinate2D=dd}";
const COORDINATE_SPAN_TYPE: &str = "{MKCoordinateSpan=dd}";

const KIND_POINTER: usize = 3;
const KIND_STRUCT: usize = 4;
const RANGE_BYTE_SIZE: usize = 16;
const FNV_OFFSET_BASIS: u64 = 0xCBF2_9CE4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01B3;
const ARCHIVE_SPECIAL_POINT: i64 = 1;
const ARCHIVE_SPECIAL_SIZE: i64 = 2;
const ARCHIVE_SPECIAL_RECT: i64 = 3;
const ARCHIVE_SPECIAL_RANGE: i64 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct EdgeInsets {
    top: f64,
    left: f64,
    bottom: f64,
    right: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DoublePair {
    first: f64,
    second: f64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TimeMapping {
    source: CmTimeRange,
    target: CmTimeRange,
}

/// A struct held by value: its Objective-C type encoding and raw bytes.
struct Boxed {
    kind: CString,
    bytes: Vec<u8>,
}

/// Allocates a new `NSValue` of `class` holding a copy of `bytes` tagged with `kind`.
pub fn value_with_bytes(class: Class, kind: &str, bytes: &[u8]) -> Id {
    let object = runtime::alloc_instance(class);
    hold_struct(object, kind, bytes);
    object
}

/// Reads the boxed struct value out of an `NSValue` when its byte length matches `T`.
pub fn value_struct<T: Copy + Default>(object: Id) -> T {
    match boxed(object) {
        Some(held) if held.bytes.len() == std::mem::size_of::<T>() => unsafe {
            (held.bytes.as_ptr() as *const T).read_unaligned()
        },
        _ => T::default(),
    }
}

/// Allocates a new `NSValue` boxing `value` under the Objective-C type encoding `kind`.
pub fn value_with<T>(kind: &str, value: &T) -> Id {
    value_with_bytes(runtime::class_named("NSValue"), kind, bytes_of(value))
}

pub(super) fn register_methods(value_class: Class) {
    class_methods(
        value_class,
        &[
            ("valueWithPointer:", value_with_pointer as usize),
            ("valueWithNonretainedObject:", value_with_pointer as usize),
            ("valueWithCGPoint:", value_with_point as usize),
            ("valueWithCGSize:", value_with_size as usize),
            ("valueWithCGRect:", value_with_rect as usize),
            ("valueWithPoint:", value_with_point as usize),
            ("valueWithSize:", value_with_size as usize),
            ("valueWithRect:", value_with_rect as usize),
            ("valueWithCGAffineTransform:", value_with_transform as usize),
            ("valueWithCATransform3D:", value_with_transform_3d as usize),
            ("valueWithUIEdgeInsets:", value_with_edge_insets as usize),
            ("valueWithEdgeInsets:", value_with_edge_insets as usize),
            (
                "valueWithDirectionalEdgeInsets:",
                value_with_directional_edge_insets as usize,
            ),
            ("valueWithUIOffset:", value_with_offset as usize),
            ("valueWithCMTime:", value_with_time as usize),
            ("valueWithCMTimeRange:", value_with_time_range as usize),
            ("valueWithCMTimeMapping:", value_with_time_mapping as usize),
            ("valueWithMKCoordinate:", value_with_coordinate as usize),
            ("valueWithMKCoordinateSpan:", value_with_coordinate_span as usize),
            ("valueWithRange:", value_with_range as usize),
            ("valueWithBytes:objCType:", value_with_bytes_type as usize),
            ("value:withObjCType:", value_with_bytes_type as usize),
        ],
    );
    methods(
        value_class,
        &[
            ("pointerValue", value_pointer as usize),
            ("nonretainedObjectValue", value_pointer as usize),
            ("getValue:", value_get as usize),
            ("getValue:size:", value_get_sized as usize),
            ("initWithBytes:objCType:", value_init_with_bytes_type as usize),
            ("objCType", value_objc_type as usize),
            ("CGPointValue", value_point as usize),
            ("CGSizeValue", value_size as usize),
            ("CGRectValue", value_rect as usize),
            ("pointValue", value_point as usize),
            ("sizeValue", value_size as usize),
            ("rectValue", value_rect as usize),
            ("CGAffineTransformValue", value_transform as usize),
            ("CATransform3DValue", value_transform_3d as usize),
            ("UIEdgeInsetsValue", value_edge_insets as usize),
            ("edgeInsetsValue", value_edge_insets as usize),
            ("directionalEdgeInsetsValue", value_edge_insets as usize),
            ("UIOffsetValue", value_double_pair as usize),
            ("CMTimeValue", value_time as usize),
            ("CMTimeRangeValue", value_time_range as usize),
            ("CMTimeMappingValue", value_time_mapping as usize),
            ("MKCoordinateValue", value_coordinate as usize),
            ("MKCoordinateSpanValue", value_coordinate_span as usize),
            ("rangeValue", value_range as usize),
            ("isEqual:", value_is_equal as usize),
            ("isEqualToValue:", value_is_equal as usize),
            ("hash", value_hash as usize),
            ("description", value_description as usize),
            ("copyWithZone:", return_self_copy as usize),
            ("encodeWithCoder:", value_encode_with_coder as usize),
            ("initWithCoder:", value_init_with_coder as usize),
        ],
    );
}

pub(super) fn get_value_imp() -> usize {
    value_get as usize
}

fn value_kind(object: Id) -> usize {
    unsafe { *((object + PAYLOAD_OFFSET) as *const usize) }
}

fn boxed(object: Id) -> Option<&'static Boxed> {
    if object == 0 || value_kind(object) != KIND_STRUCT {
        return None;
    }
    unsafe { (*((object + SECOND_WORD_OFFSET) as *const *const Boxed)).as_ref() }
}

fn hold_struct(object: Id, kind: &str, bytes: &[u8]) {
    let held = Boxed {
        kind: CString::new(kind).unwrap_or_default(),
        bytes: bytes.to_vec(),
    };
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_STRUCT;
        *((object + SECOND_WORD_OFFSET) as *mut *mut Boxed) = Box::into_raw(Box::new(held));
    }
}

fn bytes_of<T>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(value as *const T as *const u8, std::mem::size_of::<T>()) }
}

extern "C" fn value_with_point(class: Class, _: Sel, value: Point) -> Id {
    value_with_bytes(class, POINT_TYPE, bytes_of(&value))
}

extern "C" fn value_with_size(class: Class, _: Sel, value: Size) -> Id {
    value_with_bytes(class, SIZE_TYPE, bytes_of(&value))
}

extern "C" fn value_with_rect(class: Class, _: Sel, value: Rect) -> Id {
    value_with_bytes(class, RECT_TYPE, bytes_of(&value))
}

extern "C" fn value_with_transform(class: Class, _: Sel, value: Transform) -> Id {
    value_with_bytes(class, TRANSFORM_TYPE, bytes_of(&value))
}

extern "C" fn value_with_transform_3d(class: Class, _: Sel, value: Transform3D) -> Id {
    value_with_bytes(class, THREE_DIMENSIONAL_TRANSFORM_TYPE, bytes_of(&value))
}

extern "C" fn value_with_edge_insets(class: Class, _: Sel, value: EdgeInsets) -> Id {
    value_with_bytes(class, EDGE_INSETS_TYPE, bytes_of(&value))
}

extern "C" fn value_with_directional_edge_insets(class: Class, _: Sel, value: EdgeInsets) -> Id {
    value_with_bytes(class, DIRECTIONAL_TYPE, bytes_of(&value))
}

extern "C" fn value_with_offset(class: Class, _: Sel, value: DoublePair) -> Id {
    value_with_bytes(class, OFFSET_TYPE, bytes_of(&value))
}

extern "C" fn value_with_time(class: Class, _: Sel, value: CmTime) -> Id {
    value_with_bytes(class, TIME_TYPE, bytes_of(&value))
}

extern "C" fn value_with_time_range(class: Class, _: Sel, value: CmTimeRange) -> Id {
    value_with_bytes(class, TIME_RANGE_TYPE, bytes_of(&value))
}

extern "C" fn value_with_time_mapping(class: Class, _: Sel, value: TimeMapping) -> Id {
    value_with_bytes(class, TIME_MAPPING_TYPE, bytes_of(&value))
}

extern "C" fn value_with_coordinate(class: Class, _: Sel, value: DoublePair) -> Id {
    value_with_bytes(class, COORDINATE_TYPE, bytes_of(&value))
}

extern "C" fn value_with_coordinate_span(class: Class, _: Sel, value: DoublePair) -> Id {
    value_with_bytes(class, COORDINATE_SPAN_TYPE, bytes_of(&value))
}

extern "C" fn value_with_range(class: Class, _: Sel, value: Range) -> Id {
    value_with_bytes(class, RANGE_TYPE, bytes_of(&value))
}

extern "C" fn value_point(this: Id, _: Sel) -> Point {
    value_struct(this)
}

extern "C" fn value_size(this: Id, _: Sel) -> Size {
    value_struct(this)
}

extern "C" fn value_rect(this: Id, _: Sel) -> Rect {
    value_struct(this)
}

extern "C" fn value_transform(this: Id, _: Sel) -> Transform {
    match boxed(this) {
        Some(held) if held.bytes.len() == std::mem::size_of::<Transform>() => unsafe {
            (held.bytes.as_ptr() as *const Transform).read_unaligned()
        },
        _ => geometry::IDENTITY,
    }
}

extern "C" fn value_transform_3d(this: Id, _: Sel) -> Transform3D {
    match boxed(this) {
        Some(held) if held.bytes.len() == std::mem::size_of::<Transform3D>() => unsafe {
            (held.bytes.as_ptr() as *const Transform3D).read_unaligned()
        },
        _ => geometry::IDENTITY_3D,
    }
}

extern "C" fn value_range(this: Id, _: Sel) -> Range {
    match boxed(this) {
        Some(held) if held.bytes.len() == RANGE_BYTE_SIZE => unsafe {
            (held.bytes.as_ptr() as *const Range).read_unaligned()
        },
        _ => Range { location: 0, length: 0 },
    }
}

extern "C" fn value_edge_insets(this: Id, _: Sel) -> EdgeInsets {
    value_struct(this)
}

extern "C" fn value_double_pair(this: Id, _: Sel) -> DoublePair {
    value_struct(this)
}

fn value_typed_pair(this: Id, expected_prefix: &str) -> DoublePair {
    match boxed(this) {
        Some(held)
            if held.bytes.len() == std::mem::size_of::<DoublePair>()
                && held.kind.to_str().is_ok_and(|kind| kind.starts_with(expected_prefix)) =>
        unsafe { (held.bytes.as_ptr() as *const DoublePair).read_unaligned() },
        _ => DoublePair::default(),
    }
}

extern "C" fn value_coordinate(this: Id, _: Sel) -> DoublePair {
    value_typed_pair(this, "{CLLocationCoordinate2D=")
}

extern "C" fn value_coordinate_span(this: Id, _: Sel) -> DoublePair {
    value_typed_pair(this, "{MKCoordinateSpan=")
}

extern "C" fn value_time(this: Id, _: Sel) -> CmTime {
    value_struct(this)
}

extern "C" fn value_time_range(this: Id, _: Sel) -> CmTimeRange {
    value_struct(this)
}

extern "C" fn value_time_mapping(this: Id, _: Sel) -> TimeMapping {
    value_struct(this)
}

/// Reads `bytes` according to C type encoding `kind`, respecting 32-bit guest pointer/long sizes.
fn bytes_of_type(bytes: *const u8, kind: *const c_char) -> (String, Vec<u8>) {
    let kind_text = if kind.is_null() {
        String::new()
    } else {
        unsafe { runtime::cstr(kind as usize) }.to_string()
    };
    let size = system::type_size(&kind_text, system::guest_memory_at(bytes as usize).is_some()).0;
    let held = if bytes.is_null() {
        vec![0; size]
    } else {
        unsafe { std::slice::from_raw_parts(bytes, size) }.to_vec()
    };
    (kind_text, held)
}

/// `+valueWithBytes:objCType:` and `+value:withObjCType:`.
extern "C" fn value_with_bytes_type(class: Class, _: Sel, bytes: *const u8, kind: *const c_char) -> Id {
    let (kind_text, held) = bytes_of_type(bytes, kind);
    value_with_bytes(class, &kind_text, &held)
}

extern "C" fn value_init_with_bytes_type(this: Id, _: Sel, bytes: *const u8, kind: *const c_char) -> Id {
    let (kind_text, held) = bytes_of_type(bytes, kind);
    hold_struct(this, &kind_text, &held);
    this
}

extern "C" fn value_with_pointer(class: Class, _: Sel, pointer: usize) -> Id {
    let object = runtime::alloc_instance(class);
    unsafe {
        *((object + PAYLOAD_OFFSET) as *mut usize) = KIND_POINTER;
        *((object + SECOND_WORD_OFFSET) as *mut usize) = pointer;
    }
    object
}

extern "C" fn value_pointer(this: Id, _: Sel) -> usize {
    if boxed(this).is_some() {
        return 0;
    }
    unsafe { *((this + SECOND_WORD_OFFSET) as *const usize) }
}

fn narrow_host_value_for_guest(kind: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let f64_count = if kind.starts_with("{CGPoint=") || kind.starts_with("{CGSize=") || kind.starts_with("{UIOffset=") {
        Some(2)
    } else if kind.starts_with("{CGRect=") || kind.starts_with("{UIEdgeInsets=") {
        Some(4)
    } else if kind.starts_with("{CGAffineTransform=") {
        Some(6)
    } else if kind.starts_with("{CATransform3D=") {
        Some(16)
    } else {
        None
    };
    if let Some(count) = f64_count {
        if bytes.len() == count * 8 {
            let mut narrowed = Vec::with_capacity(count * 4);
            for index in 0..count {
                let value = f64::from_le_bytes(bytes[index * 8..index * 8 + 8].try_into().ok()?) as f32;
                narrowed.extend_from_slice(&value.to_le_bytes());
            }
            return Some(narrowed);
        }
    }
    if kind.starts_with("{_NSRange=") && bytes.len() == 16 {
        let location = u64::from_le_bytes(bytes[0..8].try_into().ok()?) as u32;
        let length = u64::from_le_bytes(bytes[8..16].try_into().ok()?) as u32;
        let mut narrowed = Vec::with_capacity(8);
        narrowed.extend_from_slice(&location.to_le_bytes());
        narrowed.extend_from_slice(&length.to_le_bytes());
        return Some(narrowed);
    }
    if matches!(kind.as_bytes().first().copied(), Some(b'^' | b'*' | b':')) && bytes.len() == 8 {
        let word = u64::from_le_bytes(bytes[0..8].try_into().ok()?) as u32;
        return Some(word.to_le_bytes().to_vec());
    }
    None
}

/// Copies the value out if `size` is its size; raises an exception otherwise, as Apple does.
extern "C" fn value_get_sized(this: Id, selector: Sel, out: *mut usize, size: usize) {
    // A 32-bit game's values are narrowed on their way out.
    if system::guest_memory_at(out as usize).is_none() {
        let kind = unsafe { runtime::cstr(runtime::send(this, "objCType", &[])) };
        let held = match (boxed(this), kind.as_str()) {
            (Some(held), _) => held.bytes.len(),
            (None, "c" | "B") => 1,
            (None, "s") => 2,
            (None, "i" | "f") => 4,
            _ => size_of::<usize>(),
        };
        if size != held {
            let reason =
                format!("Cannot get value with size {size}. The type encoded as {kind} is expected to be {held} bytes");
            super::raise_named("NSInvalidArgumentException", reason);
            return;
        }
    }
    value_get(this, selector, out);
}

/// Copies the boxed value out to `out`: narrows 64-bit host structs for 32-bit guest destinations.
extern "C" fn value_get(this: Id, selector: Sel, out: *mut usize) {
    if out.is_null() {
        return;
    }
    let to_guest = system::guest_memory_at(out as usize).is_some();
    match boxed(this) {
        Some(held) => {
            if to_guest {
                let tag = crate::apple::shared::properties::property_get(this, "guestEncoding").unwrap_or(0);
                if (tag == 2 || tag == 3) && held.bytes.len() == 8 {
                    let narrowed = u64::from_le_bytes(held.bytes[0..8].try_into().unwrap()) as u32;
                    unsafe { (out as *mut u32).write_unaligned(narrowed) };
                    return;
                }
                if let Ok(kind) = held.kind.to_str() {
                    if let Some(narrowed) = narrow_host_value_for_guest(kind, &held.bytes) {
                        unsafe { std::ptr::copy_nonoverlapping(narrowed.as_ptr(), out as *mut u8, narrowed.len()) };
                        return;
                    }
                }
            }
            unsafe { std::ptr::copy_nonoverlapping(held.bytes.as_ptr(), out as *mut u8, held.bytes.len()) }
        }
        // A 32-bit game's pointer is 4 bytes.
        None if to_guest => unsafe { (out as *mut u32).write_unaligned(value_pointer(this, selector) as u32) },
        None => unsafe { out.write_unaligned(value_pointer(this, selector)) },
    }
}

fn guest_objc_type(kind: &str) -> Option<&'static std::ffi::CStr> {
    if kind.starts_with("{CGPoint=") {
        Some(c"{CGPoint=ff}")
    } else if kind.starts_with("{CGSize=") {
        Some(c"{CGSize=ff}")
    } else if kind.starts_with("{UIOffset=") {
        Some(c"{UIOffset=ff}")
    } else if kind.starts_with("{CGRect=") {
        Some(c"{CGRect={CGPoint=ff}{CGSize=ff}}")
    } else if kind.starts_with("{UIEdgeInsets=") {
        Some(c"{UIEdgeInsets=ffff}")
    } else if kind.starts_with("{CGAffineTransform=") {
        Some(c"{CGAffineTransform=ffffff}")
    } else if kind.starts_with("{CATransform3D=") {
        Some(c"{CATransform3D=ffffffffffffffff}")
    } else if kind.starts_with("{_NSRange=") {
        Some(c"{_NSRange=II}")
    } else {
        None
    }
}

extern "C" fn value_objc_type(this: Id, _: Sel) -> *const c_char {
    match boxed(this) {
        Some(held) => {
            match crate::apple::shared::properties::property_get(this, "guestEncoding") {
                Some(2) => return c"l".as_ptr(),
                Some(3) => return c"L".as_ptr(),
                Some(1) => {
                    if let Ok(kind) = held.kind.to_str() {
                        if let Some(narrowed) = guest_objc_type(kind) {
                            return narrowed.as_ptr();
                        }
                    }
                }
                _ => {}
            }
            held.kind.as_ptr()
        }
        None => c"^v".as_ptr(),
    }
}

extern "C" fn value_is_equal(this: Id, selector: Sel, other: Id) -> bool {
    let same_class = {
        let runtime_state = lock();
        other != 0 && runtime_state.class_of(other) == runtime_state.class_of(this)
    };
    if !same_class {
        return false;
    }
    match (boxed(this), boxed(other)) {
        (Some(first), Some(second)) => first.kind == second.kind && first.bytes == second.bytes,
        (None, None) => value_pointer(this, selector) == value_pointer(other, selector),
        _ => false,
    }
}

extern "C" fn value_hash(this: Id, selector: Sel) -> usize {
    match boxed(this) {
        Some(held) => held.bytes.iter().fold(FNV_OFFSET_BASIS, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(FNV_PRIME)
        }) as usize,
        None => value_pointer(this, selector),
    }
}

/// Points, sizes, rectangles and ranges print by name; any other value prints its bytes.
extern "C" fn value_description(this: Id, _: Sel) -> Id {
    let pointer = value_pointer(this, 0).to_le_bytes();
    let held = boxed(this);
    let text = match held.map(|held| held.kind.to_str().unwrap_or("")) {
        Some(POINT_TYPE) => {
            let point: Point = value_struct(this);
            format!("NSPoint: {}", geometry::pair_text(point.x, point.y))
        }
        Some(SIZE_TYPE) => {
            let size: Size = value_struct(this);
            format!("NSSize: {}", geometry::pair_text(size.width, size.height))
        }
        Some(RECT_TYPE) => format!("NSRect: {}", geometry::rect_text(value_struct(this))),
        Some(RANGE_TYPE) => {
            let range = value_range(this, 0);
            format!("NSRange: {{{}, {}}}", range.location, range.length)
        }
        Some(kind @ (EDGE_INSETS_TYPE | DIRECTIONAL_TYPE)) => {
            let edges: EdgeInsets = value_struct(this);
            let name = if kind == DIRECTIONAL_TYPE {
                "NSDirectionalEdgeInsets"
            } else {
                "UIEdgeInsets"
            };
            format!(
                "{name}: {{{}, {}, {}, {}}}",
                edges.top, edges.left, edges.bottom, edges.right
            )
        }
        Some(OFFSET_TYPE) => {
            let offset: DoublePair = value_struct(this);
            format!("UIOffset: {}", geometry::pair_text(offset.first, offset.second))
        }
        Some(TRANSFORM_TYPE) => {
            let [a, b, c, d, across, down]: [f64; 6] = value_struct(this);
            format!("CGAffineTransform: {{{{{a}, {b}, {c}, {d}}}, {{{across}, {down}}}}}")
        }
        Some(TIME_TYPE) => format!("CMTime: {{{}}}", time_text(value_struct(this))),
        Some(TIME_RANGE_TYPE) => {
            let range: CmTimeRange = value_struct(this);
            let (start, length) = (time_text(range.start), time_text(range.duration));
            format!("CMTimeRange: {{{{{start}}}, {{{length}}}}}")
        }
        _ => data::bytes_text(held.map_or(&pointer[..], |held| &held.bytes)),
    };
    string::hand_out(&text)
}

/// A time as a fraction and in seconds.
fn time_text(time: CmTime) -> String {
    let seconds = time.value as f64 / f64::from(time.timescale.max(1));
    format!("{}/{} = {seconds:.3}", time.value, time.timescale)
}

/// Encodes `NSValue` into a keyed archive using Foundation's `NS.special` tags or `NS.objctype`.
///
/// Points, sizes, rects, and ranges write tags 1..=4 with text or integer fields; other structs
/// write their Objective-C type encoding and raw value; raw pointers write nothing and decode as 0.
extern "C" fn value_encode_with_coder(this: Id, _: Sel, coder: Id) {
    let Some(held) = boxed(this) else { return };
    let key = string::make;
    let put_text = |name: &str, text: String| {
        runtime::send(coder, "encodeObject:forKey:", &[string::make(&text), key(name)]);
    };
    let put_number = |name: &str, number: i64| {
        runtime::send(coder, "encodeInt64:forKey:", &[number as usize, key(name)]);
    };
    match held.kind.to_str().unwrap_or("") {
        POINT_TYPE => {
            let point: Point = value_struct(this);
            put_number("NS.special", ARCHIVE_SPECIAL_POINT);
            put_text("NS.pointval", geometry::pair_text(point.x, point.y));
        }
        SIZE_TYPE => {
            let size: Size = value_struct(this);
            put_number("NS.special", ARCHIVE_SPECIAL_SIZE);
            put_text("NS.sizeval", geometry::pair_text(size.width, size.height));
        }
        RECT_TYPE => {
            let rect: Rect = value_struct(this);
            put_number("NS.special", ARCHIVE_SPECIAL_RECT);
            put_text("NS.rectval", geometry::rect_text(rect));
        }
        RANGE_TYPE => {
            let range = value_range(this, 0);
            put_number("NS.special", ARCHIVE_SPECIAL_RANGE);
            put_number("NS.rangeval.location", range.location as i64);
            put_number("NS.rangeval.length", range.length as i64);
        }
        kind => {
            put_text("NS.objctype", kind.to_string());
            runtime::send(
                coder,
                "encodeValueOfObjCType:at:",
                &[held.kind.as_ptr() as usize, held.bytes.as_ptr() as usize],
            );
        }
    }
}

extern "C" fn value_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let key = string::make;
    let text = |name: &str| {
        let object = runtime::send(
            coder,
            "decodeObjectOfClass:forKey:",
            &[runtime::class_named("NSString"), key(name)],
        );
        if string::is_string(object) {
            string::get(object)
        } else {
            String::new()
        }
    };
    let number = |name: &str| runtime::send(coder, "decodeInt64ForKey:", &[key(name)]) as i64;
    match number("NS.special") {
        ARCHIVE_SPECIAL_POINT => {
            let [x, y] = geometry::numbers(&text("NS.pointval"));
            hold_struct(this, POINT_TYPE, bytes_of(&Point { x, y }));
        }
        ARCHIVE_SPECIAL_SIZE => {
            let [width, height] = geometry::numbers(&text("NS.sizeval"));
            hold_struct(this, SIZE_TYPE, bytes_of(&Size { width, height }));
        }
        ARCHIVE_SPECIAL_RECT => {
            let [x, y, width, height] = geometry::numbers(&text("NS.rectval"));
            hold_struct(this, RECT_TYPE, bytes_of(&Rect::new(x, y, width, height)));
        }
        ARCHIVE_SPECIAL_RANGE => {
            let range = Range {
                location: number("NS.rangeval.location") as usize,
                length: number("NS.rangeval.length") as usize,
            };
            hold_struct(this, RANGE_TYPE, bytes_of(&range));
        }
        _ => match text("NS.objctype") {
            kind if !kind.is_empty() => {
                let mut bytes = vec![0u8; system::type_size(&kind, false).0];
                let code = CString::new(kind.as_str()).unwrap_or_default();
                runtime::send(
                    coder,
                    "decodeValueOfObjCType:at:",
                    &[code.as_ptr() as usize, bytes.as_mut_ptr() as usize],
                );
                hold_struct(this, &kind, &bytes);
            }
            _ => unsafe {
                *((this + PAYLOAD_OFFSET) as *mut usize) = KIND_POINTER;
                *((this + SECOND_WORD_OFFSET) as *mut usize) = 0;
            },
        },
    }
    this
}
