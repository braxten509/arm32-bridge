//! Android `AInputQueue`, `AInputEvent`, `AKeyEvent`, and `AMotionEvent` bridges.
//!
//! Used by `super::host::handler` on Android builds. Uses `super::super::egl` (opaque handle
//! table), `super::host::looper_callback_for`, `crate::engine::runtime`, and `libandroid.so`.
//!
//! Main parts, in order: `libandroid` FFI declarations, `event` handle lookup helper, and
//! `handler` dispatch for input queues, key events, and current or historical motion events.

use super::super::egl;
use super::host::{looper_callback_for, Pointer};
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

#[link(name = "android")]
extern "C" {
    fn AInputQueue_attachLooper(queue: Pointer, looper: Pointer, ident: i32, callback: Pointer, data: Pointer);
    fn AInputQueue_detachLooper(queue: Pointer);
    fn AInputQueue_hasEvents(queue: Pointer) -> i32;
    fn AInputQueue_getEvent(queue: Pointer, event: *mut Pointer) -> i32;
    fn AInputQueue_preDispatchEvent(queue: Pointer, event: Pointer) -> i32;
    fn AInputQueue_finishEvent(queue: Pointer, event: Pointer, handled: i32);
    fn AInputEvent_getType(event: Pointer) -> i32;
    fn AInputEvent_getDeviceId(event: Pointer) -> i32;
    fn AInputEvent_getSource(event: Pointer) -> i32;
    fn AKeyEvent_getAction(event: Pointer) -> i32;
    fn AKeyEvent_getFlags(event: Pointer) -> i32;
    fn AKeyEvent_getKeyCode(event: Pointer) -> i32;
    fn AKeyEvent_getScanCode(event: Pointer) -> i32;
    fn AKeyEvent_getMetaState(event: Pointer) -> i32;
    fn AKeyEvent_getRepeatCount(event: Pointer) -> i32;
    fn AKeyEvent_getDownTime(event: Pointer) -> i64;
    fn AKeyEvent_getEventTime(event: Pointer) -> i64;
    fn AMotionEvent_getAction(event: Pointer) -> i32;
    fn AMotionEvent_getFlags(event: Pointer) -> i32;
    fn AMotionEvent_getMetaState(event: Pointer) -> i32;
    fn AMotionEvent_getButtonState(event: Pointer) -> i32;
    fn AMotionEvent_getEdgeFlags(event: Pointer) -> i32;
    fn AMotionEvent_getDownTime(event: Pointer) -> i64;
    fn AMotionEvent_getEventTime(event: Pointer) -> i64;
    fn AMotionEvent_getXOffset(event: Pointer) -> f32;
    fn AMotionEvent_getYOffset(event: Pointer) -> f32;
    fn AMotionEvent_getXPrecision(event: Pointer) -> f32;
    fn AMotionEvent_getYPrecision(event: Pointer) -> f32;
    fn AMotionEvent_getPointerCount(event: Pointer) -> usize;
    fn AMotionEvent_getPointerId(event: Pointer, index: usize) -> i32;
    fn AMotionEvent_getToolType(event: Pointer, index: usize) -> i32;
    fn AMotionEvent_getRawX(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getRawY(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getX(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getY(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getPressure(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getSize(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getTouchMajor(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getTouchMinor(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getToolMajor(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getToolMinor(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getOrientation(event: Pointer, index: usize) -> f32;
    fn AMotionEvent_getAxisValue(event: Pointer, axis: i32, index: usize) -> f32;
    fn AMotionEvent_getHistorySize(event: Pointer) -> usize;
    fn AMotionEvent_getHistoricalEventTime(event: Pointer, history_index: usize) -> i64;
    fn AMotionEvent_getHistoricalRawX(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalRawY(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalX(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalY(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalPressure(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalSize(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalTouchMajor(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalTouchMinor(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalToolMajor(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalToolMinor(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalOrientation(event: Pointer, pointer_index: usize, history_index: usize) -> f32;
    fn AMotionEvent_getHistoricalAxisValue(
        event: Pointer,
        axis: i32,
        pointer_index: usize,
        history_index: usize,
    ) -> f32;
}

/// Dispatches input-queue and input-event calls from guest code.
pub(super) fn handler(name: &str) -> Option<Handler> {
    macro_rules! event_int {
        ($function:ident) => {
            handler!(|uc, args| Ret::U32(unsafe { $function(event(args.u32())) } as u32))
        };
    }
    macro_rules! event_long {
        ($function:ident) => {
            handler!(|uc, args| Ret::U64(unsafe { $function(event(args.u32())) } as u64))
        };
    }
    macro_rules! event_float {
        ($function:ident) => {
            handler!(|uc, args| Ret::F32(unsafe { $function(event(args.u32())) }))
        };
    }
    macro_rules! pointer_int {
        ($function:ident) => {
            handler!(|uc, args| {
                let (event_handle, index) = (args.u32(), args.u32());
                Ret::U32(unsafe { $function(event(event_handle), index as usize) } as u32)
            })
        };
    }
    macro_rules! pointer_float {
        ($function:ident) => {
            handler!(|uc, args| {
                let (event_handle, index) = (args.u32(), args.u32());
                Ret::F32(unsafe { $function(event(event_handle), index as usize) })
            })
        };
    }
    macro_rules! historical_float {
        ($function:ident) => {
            handler!(|uc, args| {
                let (event_handle, pointer_index, history_index) = (args.u32(), args.u32(), args.u32());
                Ret::F32(unsafe {
                    $function(
                        event(event_handle),
                        pointer_index as usize,
                        history_index as usize,
                    )
                })
            })
        };
    }
    match name {
        "AInputQueue_attachLooper" => handler!(|uc, args| {
            let (queue, looper, ident, callback, data) = (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            let (host_callback, host_data) = looper_callback_for(queue, -1, callback, data);
            unsafe {
                AInputQueue_attachLooper(
                    egl::object_for(queue),
                    egl::object_for(looper),
                    ident,
                    host_callback,
                    host_data,
                )
            };
            Ret::Void
        }),
        "AInputQueue_detachLooper" => handler!(|uc, args| {
            unsafe { AInputQueue_detachLooper(egl::object_for(args.u32())) };
            Ret::Void
        }),
        "AInputQueue_hasEvents" => {
            handler!(|uc, args| Ret::U32(unsafe { AInputQueue_hasEvents(egl::object_for(args.u32())) } as u32))
        }
        "AInputQueue_getEvent" => handler!(|uc, args| {
            let (queue, out) = (args.u32(), args.u32());
            if out == 0 {
                return Ret::U32((-libc::EINVAL) as u32);
            }
            let mut host_event: Pointer = std::ptr::null_mut();
            let result = unsafe { AInputQueue_getEvent(egl::object_for(queue), &mut host_event) };
            if result >= 0 {
                mem().write_u32(out, egl::handle_for(host_event));
            }
            Ret::U32(result as u32)
        }),
        "AInputQueue_preDispatchEvent" => handler!(|uc, args| {
            let (queue, event_handle) = (args.u32(), args.u32());
            let result = unsafe { AInputQueue_preDispatchEvent(egl::object_for(queue), event(event_handle)) };
            if result != 0 {
                egl::forget_handle(event_handle);
            }
            Ret::U32(result as u32)
        }),
        // The event goes back to Android's pool; its handle goes with it.
        "AInputQueue_finishEvent" => handler!(|uc, args| {
            let (queue, event_handle, handled) = (args.u32(), args.u32(), args.i32());
            unsafe { AInputQueue_finishEvent(egl::object_for(queue), event(event_handle), handled) };
            egl::forget_handle(event_handle);
            Ret::Void
        }),
        "AInputEvent_getType" => event_int!(AInputEvent_getType),
        "AInputEvent_getDeviceId" => event_int!(AInputEvent_getDeviceId),
        "AInputEvent_getSource" => event_int!(AInputEvent_getSource),
        "AKeyEvent_getAction" => event_int!(AKeyEvent_getAction),
        "AKeyEvent_getFlags" => event_int!(AKeyEvent_getFlags),
        "AKeyEvent_getKeyCode" => event_int!(AKeyEvent_getKeyCode),
        "AKeyEvent_getScanCode" => event_int!(AKeyEvent_getScanCode),
        "AKeyEvent_getMetaState" => event_int!(AKeyEvent_getMetaState),
        "AKeyEvent_getRepeatCount" => event_int!(AKeyEvent_getRepeatCount),
        "AKeyEvent_getDownTime" => event_long!(AKeyEvent_getDownTime),
        "AKeyEvent_getEventTime" => event_long!(AKeyEvent_getEventTime),
        "AMotionEvent_getAction" => event_int!(AMotionEvent_getAction),
        "AMotionEvent_getFlags" => event_int!(AMotionEvent_getFlags),
        "AMotionEvent_getMetaState" => event_int!(AMotionEvent_getMetaState),
        "AMotionEvent_getButtonState" => event_int!(AMotionEvent_getButtonState),
        "AMotionEvent_getEdgeFlags" => event_int!(AMotionEvent_getEdgeFlags),
        "AMotionEvent_getDownTime" => event_long!(AMotionEvent_getDownTime),
        "AMotionEvent_getEventTime" => event_long!(AMotionEvent_getEventTime),
        "AMotionEvent_getXOffset" => event_float!(AMotionEvent_getXOffset),
        "AMotionEvent_getYOffset" => event_float!(AMotionEvent_getYOffset),
        "AMotionEvent_getXPrecision" => event_float!(AMotionEvent_getXPrecision),
        "AMotionEvent_getYPrecision" => event_float!(AMotionEvent_getYPrecision),
        "AMotionEvent_getPointerCount" => event_int!(AMotionEvent_getPointerCount),
        "AMotionEvent_getHistorySize" => event_int!(AMotionEvent_getHistorySize),
        "AMotionEvent_getPointerId" => pointer_int!(AMotionEvent_getPointerId),
        "AMotionEvent_getToolType" => pointer_int!(AMotionEvent_getToolType),
        "AMotionEvent_getRawX" => pointer_float!(AMotionEvent_getRawX),
        "AMotionEvent_getRawY" => pointer_float!(AMotionEvent_getRawY),
        "AMotionEvent_getX" => pointer_float!(AMotionEvent_getX),
        "AMotionEvent_getY" => pointer_float!(AMotionEvent_getY),
        "AMotionEvent_getPressure" => pointer_float!(AMotionEvent_getPressure),
        "AMotionEvent_getSize" => pointer_float!(AMotionEvent_getSize),
        "AMotionEvent_getTouchMajor" => pointer_float!(AMotionEvent_getTouchMajor),
        "AMotionEvent_getTouchMinor" => pointer_float!(AMotionEvent_getTouchMinor),
        "AMotionEvent_getToolMajor" => pointer_float!(AMotionEvent_getToolMajor),
        "AMotionEvent_getToolMinor" => pointer_float!(AMotionEvent_getToolMinor),
        "AMotionEvent_getOrientation" => pointer_float!(AMotionEvent_getOrientation),
        "AMotionEvent_getAxisValue" => handler!(|uc, args| {
            let (event_handle, axis, index) = (args.u32(), args.i32(), args.u32());
            Ret::F32(unsafe { AMotionEvent_getAxisValue(event(event_handle), axis, index as usize) })
        }),
        "AMotionEvent_getHistoricalEventTime" => handler!(|uc, args| {
            let (event_handle, history_index) = (args.u32(), args.u32());
            Ret::U64(unsafe { AMotionEvent_getHistoricalEventTime(event(event_handle), history_index as usize) } as u64)
        }),
        "AMotionEvent_getHistoricalRawX" => historical_float!(AMotionEvent_getHistoricalRawX),
        "AMotionEvent_getHistoricalRawY" => historical_float!(AMotionEvent_getHistoricalRawY),
        "AMotionEvent_getHistoricalX" => historical_float!(AMotionEvent_getHistoricalX),
        "AMotionEvent_getHistoricalY" => historical_float!(AMotionEvent_getHistoricalY),
        "AMotionEvent_getHistoricalPressure" => historical_float!(AMotionEvent_getHistoricalPressure),
        "AMotionEvent_getHistoricalSize" => historical_float!(AMotionEvent_getHistoricalSize),
        "AMotionEvent_getHistoricalTouchMajor" => historical_float!(AMotionEvent_getHistoricalTouchMajor),
        "AMotionEvent_getHistoricalTouchMinor" => historical_float!(AMotionEvent_getHistoricalTouchMinor),
        "AMotionEvent_getHistoricalToolMajor" => historical_float!(AMotionEvent_getHistoricalToolMajor),
        "AMotionEvent_getHistoricalToolMinor" => historical_float!(AMotionEvent_getHistoricalToolMinor),
        "AMotionEvent_getHistoricalOrientation" => historical_float!(AMotionEvent_getHistoricalOrientation),
        "AMotionEvent_getHistoricalAxisValue" => handler!(|uc, args| {
            let (event_handle, axis, pointer_index, history_index) = (args.u32(), args.i32(), args.u32(), args.u32());
            Ret::F32(unsafe {
                AMotionEvent_getHistoricalAxisValue(
                    event(event_handle),
                    axis,
                    pointer_index as usize,
                    history_index as usize,
                )
            })
        }),
        _ => None,
    }
}

fn event(handle: u32) -> Pointer {
    egl::object_for(handle)
}
