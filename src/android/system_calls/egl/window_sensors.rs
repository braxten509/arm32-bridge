//! Android `ANativeWindow`, `ALooper`, and `ASensor` handlers sharing `egl`'s handle table.
//!
//! Used by `super::handler` on Android builds. Uses `super::host` (`guest`, `host`, `forget`,
//! `Pointer`), `crate::android::system_calls::{activity, jni_host}`, `crate::engine::runtime`,
//! and `libandroid`.
//!
//! Surface locking (`ANativeWindow_lock` / `unlockAndPost`) bridges 64-bit host pixel buffers
//! through a guest heap bounce buffer and translates the 48-byte ARM64 `ANativeWindow_Buffer`
//! struct to its 44-byte ARM32 layout.
//!
//! Main parts, in order: constants, locked-window state, `libandroid` FFI declarations, `handler`
//! dispatch, and private window-buffer, sensor-copy, and looper-poll helpers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::Ordering;
use std::sync::Mutex;

use super::super::{activity, jni_host};
use super::host::{forget, guest, host, Pointer};
use super::{window_frame_rate, window_pixel_bytes};
use crate::engine::runtime::{self, mem, ArgSource, Handler, Ret};
use crate::handler;

/// `ASensorEvent` is 104 bytes with the same layout on 32- and 64-bit
/// Android (fixed-size fields only), so events are copied as bytes.
const SENSOR_EVENT_SIZE: usize = 104;

/// `-ENOMEM` returned when guest heap allocation fails during `ANativeWindow_lock`.
const OUT_OF_MEMORY: i32 = -12;

/// Matches `<android/native_window.h>` `ANativeWindow_Buffer` on 64-bit Android (48 bytes).
#[repr(C)]
#[derive(Default)]
struct HostWindowBuffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut c_void,
    reserved: [u32; 6],
}

struct LockedWindow {
    host_bits: usize,
    guest_copy: u32,
    byte_count: usize,
}

/// Guest copies of sensor lists (by manager) and names/vendors/string types (by sensor
/// and which), kept for the process, as the host keeps the originals.
static SENSOR_COPIES: Mutex<Option<HashMap<(u32, u32), u32>>> = Mutex::new(None);

/// Active software-locked native windows by host `ANativeWindow*`, cleared on unlock.
static LOCKED_WINDOWS: Mutex<Option<HashMap<usize, LockedWindow>>> = Mutex::new(None);

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: *mut jni_sys::JNIEnv, surface: jni_sys::jobject) -> Pointer;
    fn ANativeWindow_toSurface(env: *mut jni_sys::JNIEnv, window: Pointer) -> jni_sys::jobject;
    fn ANativeWindow_acquire(window: Pointer);
    fn ANativeWindow_release(window: Pointer);
    fn ANativeWindow_getWidth(window: Pointer) -> i32;
    fn ANativeWindow_getHeight(window: Pointer) -> i32;
    fn ANativeWindow_getFormat(window: Pointer) -> i32;
    fn ANativeWindow_setBuffersGeometry(window: Pointer, width: i32, height: i32, format: i32) -> i32;
    fn ANativeWindow_lock(window: Pointer, buffer: *mut HostWindowBuffer, dirty_bounds: *mut [i32; 4]) -> i32;
    fn ANativeWindow_unlockAndPost(window: Pointer) -> i32;
    fn ALooper_forThread() -> Pointer;
    fn ALooper_prepare(options: i32) -> Pointer;
    fn ALooper_acquire(looper: Pointer);
    fn ALooper_release(looper: Pointer);
    fn ALooper_wake(looper: Pointer);
    fn ALooper_pollAll(timeout: i32, fd: *mut i32, events: *mut i32, data: *mut Pointer) -> i32;
    fn ALooper_pollOnce(timeout: i32, fd: *mut i32, events: *mut i32, data: *mut Pointer) -> i32;
    fn ALooper_addFd(looper: Pointer, fd: i32, ident: i32, events: i32, callback: Pointer, data: Pointer) -> i32;
    fn ALooper_removeFd(looper: Pointer, fd: i32) -> i32;
    fn ASensorManager_getInstance() -> Pointer;
    fn ASensorManager_getInstanceForPackage(package_name: *const libc::c_char) -> Pointer;
    fn ASensorManager_getSensorList(manager: Pointer, list: *mut *const Pointer) -> i32;
    fn ASensorManager_getDefaultSensor(manager: Pointer, kind: i32) -> Pointer;
    fn ASensorManager_getDefaultSensorEx(manager: Pointer, kind: i32, wake_up: bool) -> Pointer;
    fn ASensorManager_createEventQueue(
        manager: Pointer,
        looper: Pointer,
        ident: i32,
        callback: Pointer,
        data: Pointer,
    ) -> Pointer;
    fn ASensorManager_destroyEventQueue(manager: Pointer, queue: Pointer) -> i32;
    fn ASensorManager_createSharedMemoryDirectChannel(manager: Pointer, descriptor: i32, size: usize) -> i32;
    fn ASensorManager_createHardwareBufferDirectChannel(manager: Pointer, buffer: Pointer, size: usize) -> i32;
    fn ASensorManager_destroyDirectChannel(manager: Pointer, channel_id: i32);
    fn ASensorManager_configureDirectReport(manager: Pointer, sensor: Pointer, channel_id: i32, rate: i32) -> i32;
    fn ASensor_getName(sensor: Pointer) -> *const libc::c_char;
    fn ASensor_getVendor(sensor: Pointer) -> *const libc::c_char;
    fn ASensor_getType(sensor: Pointer) -> i32;
    fn ASensor_getResolution(sensor: Pointer) -> f32;
    fn ASensor_getMinDelay(sensor: Pointer) -> i32;
    fn ASensor_getFifoMaxEventCount(sensor: Pointer) -> i32;
    fn ASensor_getFifoReservedEventCount(sensor: Pointer) -> i32;
    fn ASensor_getStringType(sensor: Pointer) -> *const libc::c_char;
    fn ASensor_getReportingMode(sensor: Pointer) -> i32;
    fn ASensor_isWakeUpSensor(sensor: Pointer) -> bool;
    fn ASensor_isDirectChannelTypeSupported(sensor: Pointer, channel_type: i32) -> bool;
    fn ASensor_getHighestDirectReportRateLevel(sensor: Pointer) -> i32;
    fn ASensorEventQueue_registerSensor(
        queue: Pointer,
        sensor: Pointer,
        sampling_period_microseconds: i32,
        max_batch_report_latency_microseconds: i64,
    ) -> i32;
    fn ASensorEventQueue_enableSensor(queue: Pointer, sensor: Pointer) -> i32;
    fn ASensorEventQueue_disableSensor(queue: Pointer, sensor: Pointer) -> i32;
    fn ASensorEventQueue_setEventRate(queue: Pointer, sensor: Pointer, microseconds: i32) -> i32;
    fn ASensorEventQueue_hasEvents(queue: Pointer) -> i32;
    fn ASensorEventQueue_getEvents(queue: Pointer, events: *mut u8, count: usize) -> isize;
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "ANativeWindow_fromSurface" => handler!(|uc, args| {
            let (_env, surface) = (args.u32(), args.u32());
            let window = unsafe { ANativeWindow_fromSurface(jni_host::env(), jni_host::to_host(surface)) };
            window_frame_rate::note_window_acquired(window);
            window_frame_rate::apply_preferred_frame_rate(window, "ANativeWindow_fromSurface");
            Ret::U32(guest(window))
        }),
        "ANativeWindow_toSurface" => handler!(|uc, args| {
            let (_env, window) = (args.u32(), args.u32());
            Ret::U32(jni_host::to_guest(unsafe {
                ANativeWindow_toSurface(jni_host::env(), host(window))
            }))
        }),
        "ANativeWindow_acquire" => handler!(|uc, args| {
            let window = host(args.u32());
            unsafe { ANativeWindow_acquire(window) };
            window_frame_rate::note_window_acquired(window);
            Ret::Void
        }),
        "ANativeWindow_release" => handler!(|uc, args| {
            let window = host(args.u32());
            window_frame_rate::note_window_released(window);
            unsafe { ANativeWindow_release(window) };
            Ret::Void
        }),
        "ANativeWindow_getWidth" => {
            handler!(|uc, args| Ret::U32(unsafe { ANativeWindow_getWidth(host(args.u32())) } as u32))
        }
        "ANativeWindow_getHeight" => {
            handler!(|uc, args| Ret::U32(unsafe { ANativeWindow_getHeight(host(args.u32())) } as u32))
        }
        "ANativeWindow_getFormat" => {
            handler!(|uc, args| Ret::U32(unsafe { ANativeWindow_getFormat(host(args.u32())) } as u32))
        }
        "ANativeWindow_setBuffersGeometry" => handler!(|uc, args| {
            let (window, width, height, format) = (host(args.u32()), args.i32(), args.i32(), args.i32());
            Ret::U32(unsafe { ANativeWindow_setBuffersGeometry(window, width, height, format) } as u32)
        }),
        "ANativeWindow_setFrameRate" => handler!(|uc, args| {
            let (window, frame_rate, compatibility) = (host(args.u32()), args.f32(), args.i32() as i8);
            Ret::U32(window_frame_rate::guest_set_frame_rate(window, frame_rate, compatibility, None) as u32)
        }),
        "ANativeWindow_setFrameRateWithChangeStrategy" => handler!(|uc, args| {
            let (window, frame_rate, compatibility, change_strategy) =
                (host(args.u32()), args.f32(), args.i32() as i8, args.i32() as i8);
            Ret::U32(
                window_frame_rate::guest_set_frame_rate(window, frame_rate, compatibility, Some(change_strategy))
                    as u32,
            )
        }),
        "ANativeWindow_lock" => handler!(|uc, args| {
            let (window, out_buffer, dirty_bounds) = (host(args.u32()), args.u32(), args.u32());
            Ret::U32(lock_window(window, out_buffer, dirty_bounds) as u32)
        }),
        "ANativeWindow_unlockAndPost" => handler!(|uc, args| {
            let window = host(args.u32());
            Ret::U32(unlock_window(window) as u32)
        }),
        "ALooper_forThread" => handler!(|uc, args| Ret::U32(guest(unsafe { ALooper_forThread() }))),
        "ALooper_prepare" => handler!(|uc, args| Ret::U32(guest(unsafe { ALooper_prepare(args.i32()) }))),
        "ALooper_acquire" => handler!(|uc, args| {
            unsafe { ALooper_acquire(host(args.u32())) };
            Ret::Void
        }),
        "ALooper_release" => handler!(|uc, args| {
            unsafe { ALooper_release(host(args.u32())) };
            Ret::Void
        }),
        "ALooper_wake" => handler!(|uc, args| {
            unsafe { ALooper_wake(host(args.u32())) };
            Ret::Void
        }),
        "ALooper_pollAll" => handler!(|uc, args| {
            let (timeout, fd, events, data) = (args.i32(), args.u32(), args.u32(), args.u32());
            Ret::U32(poll(false, timeout, fd, events, data) as u32)
        }),
        "ALooper_pollOnce" => handler!(|uc, args| {
            let (timeout, fd, events, data) = (args.i32(), args.u32(), args.u32(), args.u32());
            Ret::U32(poll(true, timeout, fd, events, data) as u32)
        }),
        "ALooper_addFd" => handler!(|uc, args| {
            let (looper, fd, ident, events, callback, data) =
                (args.u32(), args.i32(), args.i32(), args.i32(), args.u32(), args.u32());
            let (host_callback, host_data) = activity::looper_callback_for(looper, fd, callback, data);
            Ret::U32(unsafe { ALooper_addFd(host(looper), fd, ident, events, host_callback, host_data) } as u32)
        }),
        "ALooper_removeFd" => handler!(|uc, args| {
            let (looper, fd) = (args.u32(), args.i32());
            Ret::U32(unsafe { ALooper_removeFd(host(looper), fd) } as u32)
        }),
        "ASensorManager_getInstance" => {
            handler!(|uc, args| Ret::U32(guest(unsafe { ASensorManager_getInstance() })))
        }
        "ASensorManager_getInstanceForPackage" => handler!(|uc, args| {
            let package = mem().host_or_null(args.u32()) as *const libc::c_char;
            Ret::U32(guest(unsafe { ASensorManager_getInstanceForPackage(package) }))
        }),
        "ASensorManager_getSensorList" => handler!(|uc, args| {
            let (manager, out) = (args.u32(), args.u32());
            let mut list: *const Pointer = std::ptr::null();
            let count = unsafe { ASensorManager_getSensorList(host(manager), &mut list) }.max(0);
            if out != 0 {
                let array = sensor_copy((manager, 0), || {
                    let array = runtime::heap().malloc(count as u32 * 4 + 4);
                    for i in 0..count as usize {
                        mem().write_u32(array + i as u32 * 4, guest(unsafe { *list.add(i) }));
                    }
                    array
                });
                mem().write_u32(out, array);
            }
            Ret::U32(count as u32)
        }),
        "ASensorManager_getDefaultSensor" => handler!(|uc, args| {
            let (manager, kind) = (args.u32(), args.i32());
            Ret::U32(guest(unsafe { ASensorManager_getDefaultSensor(host(manager), kind) }))
        }),
        "ASensorManager_getDefaultSensorEx" => handler!(|uc, args| {
            let (manager, kind, wake_up) = (args.u32(), args.i32(), args.u32() != 0);
            Ret::U32(guest(unsafe {
                ASensorManager_getDefaultSensorEx(host(manager), kind, wake_up)
            }))
        }),
        "ASensorManager_createEventQueue" => handler!(|uc, args| {
            let (manager, looper, ident, callback, data) = (args.u32(), args.u32(), args.i32(), args.u32(), args.u32());
            // A guest callback runs through the same host trampoline as ALooper_addFd's.
            // Dropping it left the queue's fd readable forever: ALooper_pollAll(0) then
            // returned the ident nonstop and the game's loop spun a whole core (Pirates).
            // Each queue gets its own key (the fd is hidden inside the queue).
            static NEXT_KEY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(i32::MIN);
            let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
            let (host_callback, host_data) = activity::looper_callback_for(looper, key, callback, data);
            let queue = unsafe {
                ASensorManager_createEventQueue(host(manager), host(looper), ident, host_callback, host_data)
            };
            Ret::U32(guest(queue))
        }),
        "ASensorManager_destroyEventQueue" => handler!(|uc, args| {
            let (manager, queue) = (args.u32(), args.u32());
            let result = unsafe { ASensorManager_destroyEventQueue(host(manager), host(queue)) };
            forget(queue);
            Ret::U32(result as u32)
        }),
        "ASensorManager_createSharedMemoryDirectChannel" => handler!(|uc, args| {
            let (manager, descriptor, size) = (host(args.u32()), args.i32(), args.u32() as usize);
            Ret::U32(unsafe { ASensorManager_createSharedMemoryDirectChannel(manager, descriptor, size) } as u32)
        }),
        "ASensorManager_createHardwareBufferDirectChannel" => handler!(|uc, args| {
            let (manager, buffer, size) = (host(args.u32()), host(args.u32()), args.u32() as usize);
            Ret::U32(unsafe { ASensorManager_createHardwareBufferDirectChannel(manager, buffer, size) } as u32)
        }),
        "ASensorManager_destroyDirectChannel" => handler!(|uc, args| {
            let (manager, channel_id) = (host(args.u32()), args.i32());
            unsafe { ASensorManager_destroyDirectChannel(manager, channel_id) };
            Ret::Void
        }),
        "ASensorManager_configureDirectReport" => handler!(|uc, args| {
            let (manager, sensor, channel_id, rate) = (host(args.u32()), host(args.u32()), args.i32(), args.i32());
            Ret::U32(unsafe { ASensorManager_configureDirectReport(manager, sensor, channel_id, rate) } as u32)
        }),
        "ASensor_getName" => handler!(|uc, args| {
            let sensor = args.u32();
            Ret::U32(sensor_copy((sensor, 1), || {
                guest_string(unsafe { ASensor_getName(host(sensor)) })
            }))
        }),
        "ASensor_getVendor" => handler!(|uc, args| {
            let sensor = args.u32();
            Ret::U32(sensor_copy((sensor, 2), || {
                guest_string(unsafe { ASensor_getVendor(host(sensor)) })
            }))
        }),
        "ASensor_getStringType" => handler!(|uc, args| {
            let sensor = args.u32();
            Ret::U32(sensor_copy((sensor, 3), || {
                guest_string(unsafe { ASensor_getStringType(host(sensor)) })
            }))
        }),
        "ASensor_getType" => handler!(|uc, args| Ret::U32(unsafe { ASensor_getType(host(args.u32())) } as u32)),
        "ASensor_getResolution" => handler!(|uc, args| Ret::F32(unsafe { ASensor_getResolution(host(args.u32())) })),
        "ASensor_getMinDelay" => {
            handler!(|uc, args| Ret::U32(unsafe { ASensor_getMinDelay(host(args.u32())) } as u32))
        }
        "ASensor_getFifoMaxEventCount" => {
            handler!(|uc, args| Ret::U32(unsafe { ASensor_getFifoMaxEventCount(host(args.u32())) } as u32))
        }
        "ASensor_getFifoReservedEventCount" => {
            handler!(|uc, args| Ret::U32(unsafe { ASensor_getFifoReservedEventCount(host(args.u32())) } as u32))
        }
        "ASensor_getReportingMode" => {
            handler!(|uc, args| Ret::U32(unsafe { ASensor_getReportingMode(host(args.u32())) } as u32))
        }
        "ASensor_isWakeUpSensor" => {
            handler!(|uc, args| Ret::U32(u32::from(unsafe { ASensor_isWakeUpSensor(host(args.u32())) })))
        }
        "ASensor_isDirectChannelTypeSupported" => handler!(|uc, args| {
            let (sensor, channel_type) = (host(args.u32()), args.i32());
            Ret::U32(u32::from(unsafe {
                ASensor_isDirectChannelTypeSupported(sensor, channel_type)
            }))
        }),
        "ASensor_getHighestDirectReportRateLevel" => handler!(|uc, args| {
            Ret::U32(unsafe { ASensor_getHighestDirectReportRateLevel(host(args.u32())) } as u32)
        }),
        "ASensorEventQueue_registerSensor" => handler!(|uc, args| {
            let (queue, sensor, sampling_period, max_latency) =
                (host(args.u32()), host(args.u32()), args.i32(), args.i64());
            Ret::U32(unsafe { ASensorEventQueue_registerSensor(queue, sensor, sampling_period, max_latency) } as u32)
        }),
        "ASensorEventQueue_enableSensor" => handler!(|uc, args| {
            let (queue, sensor) = (args.u32(), args.u32());
            Ret::U32(unsafe { ASensorEventQueue_enableSensor(host(queue), host(sensor)) } as u32)
        }),
        "ASensorEventQueue_disableSensor" => handler!(|uc, args| {
            let (queue, sensor) = (args.u32(), args.u32());
            Ret::U32(unsafe { ASensorEventQueue_disableSensor(host(queue), host(sensor)) } as u32)
        }),
        "ASensorEventQueue_setEventRate" => handler!(|uc, args| {
            let (queue, sensor, microseconds) = (args.u32(), args.u32(), args.i32());
            Ret::U32(unsafe { ASensorEventQueue_setEventRate(host(queue), host(sensor), microseconds) } as u32)
        }),
        "ASensorEventQueue_hasEvents" => {
            handler!(|uc, args| Ret::U32(unsafe { ASensorEventQueue_hasEvents(host(args.u32())) } as u32))
        }
        "ASensorEventQueue_getEvents" => handler!(|uc, args| {
            let (queue, events, count) = (args.u32(), args.u32(), args.u32().min(256) as usize);
            let mut buffer = vec![0u8; count * SENSOR_EVENT_SIZE];
            let got = unsafe { ASensorEventQueue_getEvents(host(queue), buffer.as_mut_ptr(), count) };
            if got > 0 {
                mem().write_bytes(events, &buffer[..got as usize * SENSOR_EVENT_SIZE]);
            }
            Ret::U32(got as i32 as u32)
        }),
        _ => None,
    }
}

fn lock_window(window: Pointer, out_buffer: u32, dirty_bounds: u32) -> i32 {
    if window.is_null() || out_buffer == 0 {
        return -libc::EINVAL;
    }
    let mut host_buffer = HostWindowBuffer::default();
    let dirty_pointer = mem().host_or_null(dirty_bounds) as *mut [i32; 4];
    let status = runtime::without_gil(|| unsafe { ANativeWindow_lock(window, &mut host_buffer, dirty_pointer) });
    if status < 0 {
        return status;
    }
    let byte_count = (host_buffer.stride.max(0) as usize)
        .saturating_mul(host_buffer.height.max(0) as usize)
        .saturating_mul(window_pixel_bytes(host_buffer.format));
    let guest_copy = if host_buffer.bits.is_null() {
        0
    } else {
        let alloc_size = u32::try_from(byte_count.max(1)).unwrap_or(0);
        let copy = if alloc_size == 0 {
            0
        } else {
            runtime::heap().malloc(alloc_size)
        };
        if copy == 0 {
            runtime::without_gil(|| unsafe { ANativeWindow_unlockAndPost(window) });
            return OUT_OF_MEMORY;
        }
        if byte_count > 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(host_buffer.bits as *const u8, mem().host(copy), byte_count);
            }
        }
        let mut locked = LOCKED_WINDOWS.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(previous) = locked.get_or_insert_with(HashMap::new).insert(
            window as usize,
            LockedWindow {
                host_bits: host_buffer.bits as usize,
                guest_copy: copy,
                byte_count,
            },
        ) {
            runtime::heap().free(previous.guest_copy);
        }
        copy
    };
    let memory = mem();
    memory.write_u32(out_buffer, host_buffer.width as u32);
    memory.write_u32(out_buffer + 4, host_buffer.height as u32);
    memory.write_u32(out_buffer + 8, host_buffer.stride as u32);
    memory.write_u32(out_buffer + 12, host_buffer.format as u32);
    memory.write_u32(out_buffer + 16, guest_copy);
    for (i, &word) in host_buffer.reserved.iter().enumerate() {
        memory.write_u32(out_buffer + 20 + i as u32 * 4, word);
    }
    status
}

fn unlock_window(window: Pointer) -> i32 {
    if window.is_null() {
        return -libc::EINVAL;
    }
    let locked = LOCKED_WINDOWS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&(window as usize)));
    if let Some(entry) = locked {
        if entry.byte_count > 0 && entry.host_bits != 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(
                    mem().host(entry.guest_copy),
                    entry.host_bits as *mut u8,
                    entry.byte_count,
                );
            }
        }
        runtime::heap().free(entry.guest_copy);
    }
    runtime::without_gil(|| unsafe { ANativeWindow_unlockAndPost(window) })
}

fn sensor_copy(key: (u32, u32), make: impl FnOnce() -> u32) -> u32 {
    let mut copies = SENSOR_COPIES.lock().unwrap();
    *copies.get_or_insert_with(HashMap::new).entry(key).or_insert_with(make)
}

fn guest_string(text: *const libc::c_char) -> u32 {
    if text.is_null() {
        return 0;
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(text) }.to_bytes().to_vec();
    runtime::heap().strdup(&bytes)
}

/// Polls the host looper. The data pointer handed back is the game's own
/// 32-bit value (only fds the game added report one). A wait releases the
/// guest lock: other threads (Android's main thread passing activity events
/// to the game) must be able to run game code meanwhile.
fn poll(once: bool, timeout: i32, fd_out: u32, events_out: u32, data_out: u32) -> i32 {
    let call = move || {
        let (mut fd, mut events, mut data) = (0i32, 0i32, std::ptr::null_mut::<c_void>());
        let result = unsafe {
            if once {
                ALooper_pollOnce(timeout, &mut fd, &mut events, &mut data)
            } else {
                ALooper_pollAll(timeout, &mut fd, &mut events, &mut data)
            }
        };
        (result, fd, events, data as usize)
    };
    let (result, fd, events, data) = if timeout == 0 {
        call()
    } else {
        runtime::without_gil(call)
    };
    if fd_out != 0 {
        mem().write_u32(fd_out, fd as u32);
    }
    if events_out != 0 {
        mem().write_u32(events_out, events as u32);
    }
    if data_out != 0 {
        // Only fds the game added (sensor queues) report data here, and their
        // data is the game's own 32-bit value.
        mem().write_u32(data_out, data as u32);
    }
    result
}
