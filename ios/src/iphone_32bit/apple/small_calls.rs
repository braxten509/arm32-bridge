//! Small functions of GLKit, OpenAL, and Foundation's memory zones for 32-bit games.
//!
//! Used by `apple::register`. Most forward to the 64-bit side; zones give memory of the game's
//! own heap. Uses `super::{host_functions, register_all}` and `arm32_bridge::engine::runtime`.
//!
//! Main parts, in order: `register`, the forwarded functions, and the zones.

use arm32_bridge::engine::runtime::{self, mem, ArgSource, Ret};
use arm32_bridge::handler;

use super::{host_functions, object_to_guest, register_all, Byte, Handle, Long, Obj, Ptr, Word, F32, F64, I32, U32};
use crate::apple::core_data::string;
use crate::apple::graphics::glkit::math::{Matrix3, Matrix4, Vector3, Vector4};

/// Registers the functions.
pub fn register() {
    register_all(host_functions! {
        "GLKMatrixStackCreate" => fn(allocator: Ptr) -> Obj;
        "GLKMatrixStackPush" => fn(stack: Obj);
        "GLKMatrixStackPop" => fn(stack: Obj);
        "GLKMatrixStackSize" => fn(stack: Obj) -> I32;
        "GLKMatrixStackLoadMatrix4" => fn(stack: Obj, matrix: Matrix4);
        "GLKMatrixStackGetMatrix4" => fn(stack: Obj) -> Matrix4;
        "GLKMatrixStackGetMatrix3" => fn(stack: Obj) -> Matrix3;
        "GLKMatrixStackGetMatrix2" => fn(stack: Obj) -> Vector4;
        "GLKMatrixStackGetMatrix4Inverse" => fn(stack: Obj) -> Matrix4;
        "GLKMatrixStackGetMatrix4InverseTranspose" => fn(stack: Obj) -> Matrix4;
        "GLKMatrixStackGetMatrix3Inverse" => fn(stack: Obj) -> Matrix3;
        "GLKMatrixStackGetMatrix3InverseTranspose" => fn(stack: Obj) -> Matrix3;
        "GLKMatrixStackMultiplyMatrix4" => fn(stack: Obj, matrix: Matrix4);
        "GLKMatrixStackMultiplyMatrixStack" => fn(stack: Obj, other: Obj);
        "GLKMatrixStackTranslate" => fn(stack: Obj, x: F32, y: F32, z: F32);
        "GLKMatrixStackTranslateWithVector3" => fn(stack: Obj, by: Vector3);
        "GLKMatrixStackTranslateWithVector4" => fn(stack: Obj, by: Vector4);
        "GLKMatrixStackScale" => fn(stack: Obj, x: F32, y: F32, z: F32);
        "GLKMatrixStackScaleWithVector3" => fn(stack: Obj, by: Vector3);
        "GLKMatrixStackScaleWithVector4" => fn(stack: Obj, by: Vector4);
        "GLKMatrixStackRotate" => fn(stack: Obj, angle: F32, x: F32, y: F32, z: F32);
        "GLKMatrixStackRotateWithVector3" => fn(stack: Obj, angle: F32, axis: Vector3);
        "GLKMatrixStackRotateWithVector4" => fn(stack: Obj, angle: F32, axis: Vector4);
        "GLKMatrixStackRotateX" => fn(stack: Obj, angle: F32);
        "GLKMatrixStackRotateY" => fn(stack: Obj, angle: F32);
        "GLKMatrixStackRotateZ" => fn(stack: Obj, angle: F32);
        "GLKQuaternionAngle" => fn(quaternion: Vector4) -> F32;
        "GLKQuaternionAxis" => fn(quaternion: Vector4) -> Vector3;
        "GLKQuaternionMakeWithMatrix3" => fn(matrix: Matrix3) -> Vector4;
        "GLKQuaternionMakeWithMatrix4" => fn(matrix: Matrix4) -> Vector4;
        "GLKQuaternionRotateVector3Array" => fn(quaternion: Vector4, vectors: Ptr, count: Word);
        "GLKQuaternionRotateVector4Array" => fn(quaternion: Vector4, vectors: Ptr, count: Word);
        "NSStringFromGLKMatrix2" => fn(matrix: Vector4) -> Obj;
        "NSStringFromGLKMatrix3" => fn(matrix: Matrix3) -> Obj;
        "NSStringFromGLKMatrix4" => fn(matrix: Matrix4) -> Obj;
        "NSStringFromGLKVector2" => fn(x: F32, y: F32) -> Obj;
        "NSStringFromGLKVector3" => fn(vector: Vector3) -> Obj;
        "NSStringFromGLKVector4" => fn(vector: Vector4) -> Obj;
        "NSStringFromGLKQuaternion" => fn(quaternion: Vector4) -> Obj;
        "alGetBufferfv" => fn(buffer: U32, parameter: I32, out: Ptr);
        "alGetBufferiv" => fn(buffer: U32, parameter: I32, out: Ptr);
        "alListener3i" => fn(parameter: I32, x: I32, y: I32, z: I32);
        "alListeneriv" => fn(parameter: I32, values: Ptr);
        "alGetListeneri" => fn(parameter: I32, out: Ptr);
        "alGetListener3i" => fn(parameter: I32, x: Ptr, y: Ptr, z: Ptr);
        "alGetListeneriv" => fn(parameter: I32, out: Ptr);
        "alGetSource3i" => fn(name: U32, parameter: I32, x: Ptr, y: Ptr, z: Ptr);
        "alEnable" => fn(capability: I32);
        "alDisable" => fn(capability: I32);
        "alIsEnabled" => fn(capability: I32) -> Byte;
        "alGetBoolean" => fn(parameter: I32) -> Byte;
        "alGetDouble" => fn(parameter: I32) -> F64;
        "alGetBooleanv" => fn(parameter: I32, out: Ptr);
        "alGetIntegerv" => fn(parameter: I32, out: Ptr);
        "alGetFloatv" => fn(parameter: I32, out: Ptr);
        "alGetDoublev" => fn(parameter: I32, out: Ptr);
        "alDopplerVelocity" => fn(value: F32);
        "alcGetEnumValue" => fn(device: Handle, name: Ptr) -> I32;
        "alcCaptureOpenDevice" => fn(name: Ptr, frequency: U32, format: I32, size: I32) -> Handle;
        "alcCaptureCloseDevice" => fn(device: Handle) -> Byte;
        "NSDecimalCopy" => fn(result: Ptr, number: Ptr);
        "NSDecimalRound" => fn(result: Ptr, number: Ptr, scale: Long, rounding: Word);
        "NSMapGet" => fn(table: Obj, key: Obj) -> Obj;
        "NSMapInsert" => fn(table: Obj, key: Obj, value: Obj);
        "NSMapRemove" => fn(table: Obj, key: Obj);
        "NSCountMapTable" => fn(table: Obj) -> Word;
        "NSResetMapTable" => fn(table: Obj);
    });
    register_zones();
}

/// Zones are only tokens: all memory comes from the game's one heap.
fn register_zones() {
    let own = [
        (
            "NSZoneMalloc",
            handler!(|_uc, args| {
                let (_zone, bytes) = (args.u32(), args.u32());
                Ret::U32(runtime::heap().malloc(bytes.max(1)))
            }),
        ),
        (
            "NSZoneCalloc",
            handler!(|_uc, args| {
                let (_zone, count, bytes) = (args.u32(), args.u32(), args.u32());
                let Some(size) = count.checked_mul(bytes) else {
                    return Ret::U32(0);
                };
                let address = runtime::heap().malloc(size.max(1));
                if address != 0 {
                    unsafe { std::ptr::write_bytes(mem().host(address), 0, size as usize) };
                }
                Ret::U32(address)
            }),
        ),
        (
            "NSZoneRealloc",
            handler!(|_uc, args| {
                let (_zone, address, bytes) = (args.u32(), args.u32(), args.u32());
                Ret::U32(if address == 0 {
                    runtime::heap().malloc(bytes.max(1))
                } else {
                    runtime::heap().realloc(address, bytes.max(1))
                })
            }),
        ),
        (
            "NSZoneFree",
            handler!(|_uc, args| {
                let (_zone, address) = (args.u32(), args.u32());
                if address != 0 {
                    runtime::heap().free(address);
                }
                Ret::Void
            }),
        ),
        (
            "NSZoneName",
            handler!(|_uc, _args| Ret::U32(object_to_guest(string::make("DefaultMallocZone")))),
        ),
    ];
    for (name, handler) in own {
        super::super::function(name, handler.expect(name));
    }
}
