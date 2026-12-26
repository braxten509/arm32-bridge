//! Newer iPhone functions and constants for 32-bit games: matrices, exact decimals, checksums and named constants.
//!
//! Used by `apple::register`, after everything made from Apple's iOS 6.1 headers, as those know nothing newer.
//! Uses `super::{host_functions, object_constant, struct_constant}` and the 64-bit side's own functions and constants.
//!
//! Main parts, in order: `plain_floats`, `register`, the functions, ranges, recording, and constants that hold an object.

use arm32_bridge::engine::runtime::{mem, ArgSource, Args, Handler, Ret, Uc};
use arm32_bridge::{handler, iphone_32bit};

use super::arguments::struct_kind;
use super::{
    handle_to_guest, host_fn, host_functions, no_host_function, object_constant, object_to_host, struct_constant, Bool,
    GuestStruct, Long, Obj, ObjOut, Param, Ptr, Return, Word, F32, I32, U32,
};
use crate::apple::graphics::glkit::math::{Matrix3, Matrix4, Vector3, Vector4};
use crate::apple::graphics::scene_kit::math::{ScnMatrix4, ScnVector3, ScnVector4};
use crate::apple_objects::runtime;
use crate::iphone_32bit::data_words;
use crate::iphone_32bit::objects::bridge::is_host_object;
use crate::loader::symbols;

/// `kAudio_ParamError`.
const AUDIO_PARAM_ERROR: i32 = -50;

/// Makes a structure that holds nothing but C floats known to `host_functions`.
macro_rules! plain_floats {
    ($($host:ty, $count:literal, |$fields:ident| $make:expr, |$own:ident| $list:expr;)*) => {$(
        impl GuestStruct for $host {
            const FIELDS: usize = $count;
            fn from_fields(fields: &[f64]) -> $host {
                let $fields: [f32; $count] = std::array::from_fn(|place| fields[place] as f32);
                $make
            }
            fn fields(&self) -> Vec<f64> {
                let $own = self;
                $list.iter().map(|&field| f64::from(field)).collect()
            }
        }
        struct_kind!($host);
    )*};
}

plain_floats! {
    Matrix3, 9, |values| Matrix3 { values }, |matrix| matrix.values;
    Matrix4, 16, |values| Matrix4 { values }, |matrix| matrix.values;
    Vector3, 3, |values| Vector3 { values }, |vector| vector.values;
    Vector4, 4, |values| Vector4 { values }, |vector| vector.values;
    ScnMatrix4, 16, |values| ScnMatrix4 { values }, |matrix| matrix.values;
    ScnVector3, 3, |values| ScnVector3 { x: values[0], y: values[1], z: values[2] }, |vector| [vector.x, vector.y, vector.z];
    ScnVector4, 4, |values| ScnVector4 { x: values[0], y: values[1], z: values[2], w: values[3] },
        |vector| [vector.x, vector.y, vector.z, vector.w];
}

/// Registers what the lists made from Apple's older headers leave out.
pub fn register() {
    super::register_all(functions());
    let own: [(&str, Option<Handler>); 3] = [
        ("NSUnionRange", handler!(|_uc, args| give_range(args, union))),
        (
            "NSIntersectionRange",
            handler!(|_uc, args| give_range(args, intersection)),
        ),
        (
            "AudioQueueNewInput",
            handler!(|uc, args| {
                let (format, _, _, run_loop, mode, flags, out) = (
                    args.u32(),
                    args.u32(),
                    args.u32(),
                    object_to_host(args.u32()),
                    object_to_host(args.u32()),
                    args.u32(),
                    args.u32(),
                );
                new_input(uc, format, (run_loop, mode), flags, out)
            }),
        ),
    ];
    for (name, handler) in own {
        super::super::function(name, handler.expect(name));
    }
    struct_constant::<Matrix4>("GLKMatrix4Identity");
    struct_constant::<Matrix3>("GLKMatrix3Identity");
    struct_constant::<ScnMatrix4>("SCNMatrix4Identity");
    struct_constant::<ScnVector3>("SCNVector3Zero");
    struct_constant::<ScnVector4>("SCNVector4Zero");
    register_object_constants();
}

fn functions() -> Vec<(&'static str, Handler)> {
    host_functions! {
        "GLKMatrix3Invert" => fn(matrix: Matrix3, invertible: Ptr) -> Matrix3;
        "GLKMatrix3InvertAndTranspose" => fn(matrix: Matrix3, invertible: Ptr) -> Matrix3;
        "GLKMatrix4Invert" => fn(matrix: Matrix4, invertible: Ptr) -> Matrix4;
        "GLKMatrix4InvertAndTranspose" => fn(matrix: Matrix4, invertible: Ptr) -> Matrix4;
        "GLKQuaternionSlerp" => fn(start: Vector4, end: Vector4, fraction: F32) -> Vector4;
        "GLKMathProject" => fn(object: Vector3, model: Matrix4, projection: Matrix4, viewport: Ptr) -> Vector3;
        "GLKMathUnproject" => fn(window: Vector3, model: Matrix4, projection: Matrix4, viewport: Ptr, success: Ptr) -> Vector3;
        "SCNMatrix4MakeTranslation" => fn(x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4MakeScale" => fn(x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4MakeRotation" => fn(angle: F32, x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4Translate" => fn(matrix: ScnMatrix4, x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4Scale" => fn(matrix: ScnMatrix4, x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4Rotate" => fn(matrix: ScnMatrix4, angle: F32, x: F32, y: F32, z: F32) -> ScnMatrix4;
        "SCNMatrix4Invert" => fn(matrix: ScnMatrix4) -> ScnMatrix4;
        "SCNMatrix4Mult" => fn(first: ScnMatrix4, second: ScnMatrix4) -> ScnMatrix4;
        "SCNMatrix4IsIdentity" => fn(matrix: ScnMatrix4) -> Bool;
        "SCNMatrix4EqualToMatrix4" => fn(first: ScnMatrix4, second: ScnMatrix4) -> Bool;
        "SCNVector3EqualToVector3" => fn(first: ScnVector3, second: ScnVector3) -> Bool;
        "SCNVector4EqualToVector4" => fn(first: ScnVector4, second: ScnVector4) -> Bool;
        "SCNMatrix4FromGLKMatrix4" => fn(matrix: Matrix4) -> ScnMatrix4;
        "SCNMatrix4ToGLKMatrix4" => fn(matrix: ScnMatrix4) -> Matrix4;
        "NSDecimalAdd" => fn(result: Ptr, first: Ptr, second: Ptr, rounding: Word) -> Word;
        "NSDecimalSubtract" => fn(result: Ptr, first: Ptr, second: Ptr, rounding: Word) -> Word;
        "NSDecimalMultiply" => fn(result: Ptr, first: Ptr, second: Ptr, rounding: Word) -> Word;
        "NSDecimalDivide" => fn(result: Ptr, first: Ptr, second: Ptr, rounding: Word) -> Word;
        "NSDecimalPower" => fn(result: Ptr, number: Ptr, power: Word, rounding: Word) -> Word;
        "NSDecimalCompare" => fn(first: Ptr, second: Ptr) -> Long;
        "NSDecimalCompact" => fn(number: Ptr);
        "NSDecimalString" => fn(number: Ptr, locale: Obj) -> Obj;
        "CCHmacInit" => fn(context: Ptr, algorithm: U32, key: Ptr, length: Word);
        "CCHmacUpdate" => fn(context: Ptr, data: Ptr, length: Word);
        "CCHmacFinal" => fn(context: Ptr, result: Ptr);
        "CCRandomGenerateBytes" => fn(bytes: Ptr, count: Word) -> I32;
        "CFAutorelease" => fn(object: Obj) -> Obj;
        "SecCopyErrorMessageString" => fn(status: I32, reserved: Ptr) -> Obj;
        "SecTrustEvaluateWithError" => fn(trust: Obj, error: ObjOut) -> Bool;
        "UIContentSizeCategoryCompareToCategory" => fn(first: Obj, second: Obj) -> Long;
    }
}

/// Two ranges, each a start and a length, made into one that goes back through the hidden first pointer.
fn give_range(args: &mut Args, joined: fn([u32; 2], [u32; 2]) -> [u32; 2]) -> Ret {
    let out = args.u32();
    let first = [args.u32(), args.u32()];
    let second = [args.u32(), args.u32()];
    for (address, value) in [out, out + 4].into_iter().zip(joined(first, second)) {
        mem().write_u32(address, value);
    }
    Ret::U32(out)
}

fn union(first: [u32; 2], second: [u32; 2]) -> [u32; 2] {
    let start = first[0].min(second[0]);
    let end = first[0].wrapping_add(first[1]).max(second[0].wrapping_add(second[1]));
    [start, end.wrapping_sub(start)]
}

fn intersection(first: [u32; 2], second: [u32; 2]) -> [u32; 2] {
    let start = first[0].max(second[0]);
    let end = first[0].wrapping_add(first[1]).min(second[0].wrapping_add(second[1]));
    if end > start {
        [start, end - start]
    } else {
        [0, 0]
    }
}

/// `AudioQueueNewInput(format, callback, userData, runLoop, mode, flags, *queue)`: recording starts, but nothing is
/// ever heard, as on an iPhone whose owner said no to the microphone.
fn new_input(uc: &mut Uc, format: u32, loop_and_mode: (usize, usize), flags: u32, out: u32) -> Ret {
    type NewInput = unsafe extern "C" fn(*const u8, usize, usize, usize, usize, u32, *mut usize) -> i32;
    let Some(make) = host_fn!("AudioQueueNewInput": NewInput) else {
        return no_host_function(uc, "AudioQueueNewInput");
    };
    if out == 0 {
        return Ret::U32(AUDIO_PARAM_ERROR as u32);
    }
    let (run_loop, mode) = loop_and_mode;
    let mut queue = 0usize;
    let status = unsafe { make(mem().host_or_null(format), 0, 0, run_loop, mode, flags, &mut queue) };
    mem().write_u32(out, if status == 0 { handle_to_guest(queue) } else { 0 });
    Ret::U32(status as u32)
}

/// Gives the names of texts and other objects that only the 64-bit side knows, such as `SCNLightTypeOmni`.
fn register_object_constants() {
    let block_class = symbols::lookup("__NSConcreteGlobalBlock").map_or(0, |(address, _)| address);
    for name in symbols::word_names() {
        // Apple's texts start with a capital letter or a `k`; other words may be masks that look like addresses.
        if !name.starts_with(|first: char| first.is_ascii_uppercase() || first == 'k') {
            continue;
        }
        if iphone_32bit::provides_data(&name) || iphone_32bit::provides_function(&name) {
            continue;
        }
        let Some((address, _)) = symbols::lookup(&name) else {
            continue;
        };
        let word = unsafe { *(address as *const usize) };
        // Other words are counts and the like.
        if !is_host_object(word) {
            continue;
        }
        if runtime::lock().class_of(word) == block_class {
            // Blocks that free a buffer, such as `NSDataDeallocatorFree`: none, so the buffer stays.
            data_words(&name, vec![0]);
        } else {
            object_constant(Box::leak(name.into_boxed_str()));
        }
    }
}
