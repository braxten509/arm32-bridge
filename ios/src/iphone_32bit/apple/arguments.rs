//! Argument and return value converters for 32-bit Apple C framework calls.
//!
//! Used by `apple/mod.rs` (which re-exports every marker type and trait publicly) and by all
//! framework binding modules inside `ios/src/iphone_32bit/apple/` and `ios/src/iphone_32bit/crypto.rs`.
//!
//! Uses `super::{guest_pointer, guest_text, handle_to_guest, handle_to_host, object_to_guest,
//! object_to_host}`, `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`, and
//! `arm32_bridge::engine::runtime`.
//!
//! Main parts, in order: `Param` and `Return` traits, scalar and handle/object marker types with
//! their trait implementations, `GuestStruct` and Core Graphics geometry converters, thread-local
//! pointer-copy markers (`AffinePtr`, `ColorPtr`), and struct-by-value `Param`/`Return` wiring.

use std::cell::Cell;

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Ret};

use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, Transform3D, IDENTITY};
use crate::apple_objects::runtime as objc_runtime;

use super::{guest_pointer, guest_text, handle_to_guest, handle_to_host, object_to_guest, object_to_host};

/// How one argument is read from the guest's words and given to the host.
///
/// Types that need post-call write-back (such as pointer out-parameters whose host width differs
/// from 32-bit) carry that state in `State` and flush it back to guest memory in `finish`.
pub trait Param {
    type Host;
    type State;

    fn read(args: &mut Args) -> Self::Host
    where
        Self::State: Default,
    {
        Self::prepare(args).0
    }

    fn prepare(args: &mut Args) -> (Self::Host, Self::State);

    fn finish(_state: Self::State) {}
}

/// How a host result goes back to the guest.
///
/// `out` is the hidden result pointer, read first when `STRET` is true.
pub trait Return {
    type Host;
    const STRET: bool = false;
    fn give(value: Self::Host, out: u32) -> Ret;
}

/// A 32-bit unsigned integer (enums, GLuint, OSStatus).
pub struct U32;

/// A 32-bit signed integer.
pub struct I32;

/// A 16-bit unsigned integer (`UniChar`, `UInt16`).
pub struct U16;

/// A 16-bit signed integer (`SInt16`).
pub struct I16;

/// An 8-bit signed integer (`SInt8`, `int8_t`).
pub struct I8;

/// A 64-bit unsigned integer (`UInt64`, `uint64_t`), read from two packed words.
pub struct U64;

/// Unsigned pointer-sized integer (`size_t`, `NSUInteger`), zero-extended to 64 bits.
pub struct Word;

/// Signed pointer-sized integer (`CFIndex`, `NSInteger`), sign-extended to 64 bits.
pub struct Long;

/// A 32-bit floating-point value.
pub struct F32;

/// A 64-bit floating-point value.
pub struct F64;

/// `CGFloat`: a 32-bit float in the guest and a 64-bit double in the host.
pub struct Float;

/// A boolean byte (`BOOL`, `Boolean`).
pub struct Bool;

/// A single byte (`Boolean`, `ALboolean`, `GLboolean`).
pub struct Byte;

/// A 64-bit signed integer (`SInt64`), read from two packed words.
pub struct I64;

/// A guest memory pointer (0 stays null).
pub struct Ptr;

/// A host Apple object bridged to a guest word.
pub struct Obj;

/// A non-object host pointer bridged through the handle table.
pub struct Handle;

/// A C string result copied once into permanent guest memory.
pub struct CStr;

/// An Objective-C selector read as a guest C string and mapped to the host selector.
pub struct Sel;

/// `const CGAffineTransform*` copied into thread-local host storage for the call (null stays null).
pub struct AffinePtr;

/// `const CGFloat*` colour components (up to 4) copied into thread-local host storage for the call.
pub struct ColorPtr;

/// Core Graphics structs whose fields are `CGFloat` (32-bit floats in the guest, 64-bit on the host).
pub trait GuestStruct: Sized + Copy {
    const FIELDS: usize;
    fn from_fields(fields: &[f64]) -> Self;
    fn fields(&self) -> Vec<f64>;

    fn read_args(args: &mut Args) -> Self {
        let fields: Vec<f64> = (0..Self::FIELDS).map(|_| args.f32() as f64).collect();
        Self::from_fields(&fields)
    }

    fn read_guest(address: u32) -> Self {
        let fields: Vec<f64> = (0..Self::FIELDS as u32)
            .map(|i| f32::from_bits(mem().read_u32(address + i * 4)) as f64)
            .collect();
        Self::from_fields(&fields)
    }

    fn write_guest(&self, address: u32) {
        for (i, value) in self.fields().into_iter().enumerate() {
            mem().write_u32(address + i as u32 * 4, (value as f32).to_bits());
        }
    }
}

thread_local! {
    /// Converted copies a host call reads through a pointer, alive for the call.
    static AFFINE: Cell<Transform> = const { Cell::new(IDENTITY) };
    static COLOR: Cell<[f64; 4]> = const { Cell::new([0.0; 4]) };
}

impl Param for U32 {
    type Host = u32;
    type State = ();
    fn prepare(args: &mut Args) -> (u32, ()) {
        (args.u32(), ())
    }
}

impl Param for I32 {
    type Host = i32;
    type State = ();
    fn prepare(args: &mut Args) -> (i32, ()) {
        (args.i32(), ())
    }
}

impl Param for U16 {
    type Host = u16;
    type State = ();
    fn prepare(args: &mut Args) -> (u16, ()) {
        (args.u32() as u16, ())
    }
}

impl Param for I16 {
    type Host = i16;
    type State = ();
    fn prepare(args: &mut Args) -> (i16, ()) {
        (args.u32() as i16, ())
    }
}

impl Param for I8 {
    type Host = i8;
    type State = ();
    fn prepare(args: &mut Args) -> (i8, ()) {
        (args.u32() as i8, ())
    }
}

impl Param for U64 {
    type Host = u64;
    type State = ();
    fn prepare(args: &mut Args) -> (u64, ()) {
        (args.u64(), ())
    }
}

impl Param for Word {
    type Host = usize;
    type State = ();
    fn prepare(args: &mut Args) -> (usize, ()) {
        (args.u32() as usize, ())
    }
}

impl Param for Long {
    type Host = isize;
    type State = ();
    fn prepare(args: &mut Args) -> (isize, ()) {
        (args.i32() as isize, ())
    }
}

impl Param for F32 {
    type Host = f32;
    type State = ();
    fn prepare(args: &mut Args) -> (f32, ()) {
        (args.f32(), ())
    }
}

impl Param for F64 {
    type Host = f64;
    type State = ();
    fn prepare(args: &mut Args) -> (f64, ()) {
        (args.f64(), ())
    }
}

impl Param for Float {
    type Host = f64;
    type State = ();
    fn prepare(args: &mut Args) -> (f64, ()) {
        (args.f32() as f64, ())
    }
}

impl Param for Bool {
    type Host = u8;
    type State = ();
    fn prepare(args: &mut Args) -> (u8, ()) {
        (u8::from(args.u32() & 0xff != 0), ())
    }
}

impl Param for Byte {
    type Host = u8;
    type State = ();
    fn prepare(args: &mut Args) -> (u8, ()) {
        (args.u32() as u8, ())
    }
}

impl Param for I64 {
    type Host = i64;
    type State = ();
    fn prepare(args: &mut Args) -> (i64, ()) {
        (args.i64(), ())
    }
}

impl Param for Ptr {
    type Host = *mut u8;
    type State = ();
    fn prepare(args: &mut Args) -> (*mut u8, ()) {
        (mem().host_or_null(args.u32()), ())
    }
}

impl Param for Obj {
    type Host = usize;
    type State = ();
    fn prepare(args: &mut Args) -> (usize, ()) {
        (object_to_host(args.u32()), ())
    }
}

impl Param for Handle {
    type Host = usize;
    type State = ();
    fn prepare(args: &mut Args) -> (usize, ()) {
        (handle_to_host(args.u32()), ())
    }
}

impl Param for Sel {
    type Host = usize;
    type State = ();
    fn prepare(args: &mut Args) -> (usize, ()) {
        let selector = match args.u32() {
            0 => 0,
            name => objc_runtime::sel(&mem().string(name)),
        };
        (selector, ())
    }
}

impl Param for AffinePtr {
    type Host = *const Transform;
    type State = ();
    fn prepare(args: &mut Args) -> (*const Transform, ()) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null(), ());
        }
        let pointer = AFFINE.with(|slot| {
            slot.set(Transform::read_guest(guest));
            slot.as_ptr() as *const Transform
        });
        (pointer, ())
    }
}

impl Param for ColorPtr {
    type Host = *const f64;
    type State = ();
    fn prepare(args: &mut Args) -> (*const f64, ()) {
        let guest = args.u32();
        if guest == 0 {
            return (std::ptr::null(), ());
        }
        let pointer = COLOR.with(|slot| {
            slot.set([0, 1, 2, 3].map(|i| f32::from_bits(mem().read_u32(guest + i * 4)) as f64));
            slot.as_ptr() as *const f64
        });
        (pointer, ())
    }
}

impl Return for () {
    type Host = ();
    fn give(_: (), _: u32) -> Ret {
        Ret::Void
    }
}

impl Return for U32 {
    type Host = u32;
    fn give(value: u32, _: u32) -> Ret {
        Ret::U32(value)
    }
}

impl Return for I32 {
    type Host = i32;
    fn give(value: i32, _: u32) -> Ret {
        Ret::U32(value as u32)
    }
}

impl Return for U16 {
    type Host = u16;
    fn give(value: u16, _: u32) -> Ret {
        Ret::U32(value as u32)
    }
}

impl Return for I16 {
    type Host = i16;
    fn give(value: i16, _: u32) -> Ret {
        Ret::U32(value as i32 as u32)
    }
}

impl Return for I8 {
    type Host = i8;
    fn give(value: i8, _: u32) -> Ret {
        Ret::U32(value as i32 as u32)
    }
}

impl Return for U64 {
    type Host = u64;
    fn give(value: u64, _: u32) -> Ret {
        Ret::U64(value)
    }
}

impl Return for I64 {
    type Host = i64;
    fn give(value: i64, _: u32) -> Ret {
        Ret::U64(value as u64)
    }
}

impl Return for Word {
    type Host = usize;
    fn give(value: usize, _: u32) -> Ret {
        Ret::U32(value as u32)
    }
}

impl Return for Long {
    type Host = isize;
    fn give(value: isize, _: u32) -> Ret {
        Ret::U32(value as u32)
    }
}

impl Return for F32 {
    type Host = f32;
    fn give(value: f32, _: u32) -> Ret {
        Ret::F32(value)
    }
}

impl Return for F64 {
    type Host = f64;
    fn give(value: f64, _: u32) -> Ret {
        Ret::F64(value)
    }
}

impl Return for Float {
    type Host = f64;
    fn give(value: f64, _: u32) -> Ret {
        Ret::F32(value as f32)
    }
}

impl Return for Bool {
    type Host = u8;
    fn give(value: u8, _: u32) -> Ret {
        Ret::U32(u32::from(value != 0))
    }
}

impl Return for Byte {
    type Host = u8;
    fn give(value: u8, _: u32) -> Ret {
        Ret::U32(value as u32)
    }
}

impl Return for Obj {
    type Host = usize;
    fn give(value: usize, _: u32) -> Ret {
        Ret::U32(object_to_guest(value))
    }
}

impl Return for Handle {
    type Host = usize;
    fn give(value: usize, _: u32) -> Ret {
        Ret::U32(handle_to_guest(value))
    }
}

impl Return for CStr {
    type Host = usize;
    fn give(value: usize, _: u32) -> Ret {
        Ret::U32(guest_text(value))
    }
}

/// A pointer into guest memory (data bytes the host keeps there).
impl Return for Ptr {
    type Host = usize;
    fn give(value: usize, _: u32) -> Ret {
        Ret::U32(guest_pointer(value))
    }
}

impl GuestStruct for Point {
    const FIELDS: usize = 2;
    fn from_fields(fields: &[f64]) -> Point {
        Point {
            x: fields[0],
            y: fields[1],
        }
    }
    fn fields(&self) -> Vec<f64> {
        vec![self.x, self.y]
    }
}

impl GuestStruct for Size {
    const FIELDS: usize = 2;
    fn from_fields(fields: &[f64]) -> Size {
        Size {
            width: fields[0],
            height: fields[1],
        }
    }
    fn fields(&self) -> Vec<f64> {
        vec![self.width, self.height]
    }
}

impl GuestStruct for Rect {
    const FIELDS: usize = 4;
    fn from_fields(fields: &[f64]) -> Rect {
        Rect::new(fields[0], fields[1], fields[2], fields[3])
    }
    fn fields(&self) -> Vec<f64> {
        vec![self.origin.x, self.origin.y, self.size.width, self.size.height]
    }
}

/// `UIEdgeInsets` (top, left, bottom, right).
impl GuestStruct for [f64; 4] {
    const FIELDS: usize = 4;
    fn from_fields(fields: &[f64]) -> [f64; 4] {
        fields.try_into().unwrap()
    }
    fn fields(&self) -> Vec<f64> {
        self.to_vec()
    }
}

impl GuestStruct for Transform {
    const FIELDS: usize = 6;
    fn from_fields(fields: &[f64]) -> Transform {
        Transform {
            a: fields[0],
            b: fields[1],
            c: fields[2],
            d: fields[3],
            tx: fields[4],
            ty: fields[5],
        }
    }
    fn fields(&self) -> Vec<f64> {
        vec![self.a, self.b, self.c, self.d, self.tx, self.ty]
    }
}

impl GuestStruct for Transform3D {
    const FIELDS: usize = 16;
    fn from_fields(fields: &[f64]) -> Transform3D {
        Transform3D(fields.try_into().unwrap())
    }
    fn fields(&self) -> Vec<f64> {
        self.0.to_vec()
    }
}

macro_rules! struct_kind {
    ($($host:ty),*) => {$(
        impl Param for $host {
            type Host = $host;
            type State = ();
            fn prepare(args: &mut Args) -> ($host, ()) {
                (<$host as GuestStruct>::read_args(args), ())
            }
        }
        impl Return for $host {
            type Host = $host;
            const STRET: bool = true;
            fn give(value: $host, out: u32) -> Ret {
                if out != 0 {
                    value.write_guest(out);
                }
                Ret::U32(out)
            }
        }
    )*};
}

pub(super) use struct_kind;

struct_kind!(Point, Size, Rect, Transform, Transform3D);
