//! AudioToolbox C bindings for 32-bit iPhone games.
//!
//! Used by `apple::register` and `apple::audio_tests`. Bridges `AudioFile`, `ExtAudioFile`,
//! system sounds, `AudioComponent` / RemoteIO audio units, `AUGraph`, and C `AudioSession` calls
//! onto the 64-bit implementations in `crate::apple::audio` and `crate::apple::media`.
//!
//! Uses `super::audio_render`, `crate::apple::audio::{extended_audio_file, sound}`, and
//! `arm32_bridge::engine::runtime`.
//!
//! Main parts, in order: re-exports from `audio_render`, AudioToolbox constants, public
//! `with_host_buffer_list` and `register`, and internal `open_into` helper.

pub(crate) use super::audio_render::guest_render_for;
#[cfg(feature = "own_tests")]
pub(crate) use super::audio_render::{guest_render, retired_render_threads};

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use arm32_bridge::engine::runtime::{self, mem, Arg, ArgSource, Ret};
use arm32_bridge::handler;

use crate::apple::audio::extended_audio_file::{BUFFER_LIST_FIRST, BUFFER_SIZE};
use crate::apple::audio::sound::MAX_RENDER_BYTES;

use super::audio_render::{alloc_input_scratch, guest_interruption, host_callback};
use super::{
    forget_handle, handle_to_guest, handle_to_host, host_fn, host_functions, object_to_guest, object_to_host,
    register_all, Byte, Handle, Obj, Ptr, F32, I32, I64, U32,
};

/// `kAudioUnitProperty_SetRenderCallback`.
const SET_RENDER_CALLBACK: u32 = 23;
/// `kAudioUnitErr_InvalidPropertyValue`.
const INVALID_PROPERTY_VALUE: i32 = -10851;
/// `kAudio_ParamError`.
const AUDIO_PARAM_ERROR: i32 = -50;
/// `kAudio_MemFullError`.
const AUDIO_MEM_FULL_ERROR: i32 = -108;
/// `kAudioSessionProperty_AudioRoute` (`'rout'`).
const AUDIO_SESSION_ROUTE: u32 = u32::from_be_bytes(*b"rout");
/// `kAudioSessionProperty_AudioRouteDescription` (`'rdes'`).
const AUDIO_SESSION_ROUTE_DESCRIPTION: u32 = u32::from_be_bytes(*b"rdes");
/// `kAudioSessionBadPropertySizeError` (`'!siz'`).
const AUDIO_SESSION_BAD_SIZE: i32 = u32::from_be_bytes(*b"!siz") as i32;
const GUEST_BUFFER_STRIDE: u32 = 12;

static AUDIO_FILE_CALLBACKS: Mutex<Option<HashMap<usize, (u32, u32, u32)>>> = Mutex::new(None);
static NEXT_AUDIO_FILE_KEY: AtomicUsize = AtomicUsize::new(1);

/// Rebuilds a 32-bit guest `AudioBufferList` in 64-bit host layout for `work`, then copies byte sizes back.
pub fn with_host_buffer_list<R>(guest: u32, work: impl FnOnce(usize) -> R) -> Option<R> {
    if guest == 0 {
        return None;
    }
    let count = mem().read_u32(guest) as usize;
    let mut host = vec![0u64; (BUFFER_LIST_FIRST + count.max(1) * BUFFER_SIZE) / 8];
    let bytes = host.as_mut_ptr() as *mut u8;
    unsafe {
        *(bytes as *mut u32) = count as u32;
        for i in 0..count {
            let from = guest + 4 + i as u32 * GUEST_BUFFER_STRIDE;
            let target = bytes.add(BUFFER_LIST_FIRST + i * BUFFER_SIZE);
            *(target as *mut u32) = mem().read_u32(from);
            *(target.add(4) as *mut u32) = mem().read_u32(from + 4);
            *(target.add(8) as *mut *mut u8) = mem().host_or_null(mem().read_u32(from + 8));
        }
    }
    let result = work(bytes as usize);
    for i in 0..count {
        let size = unsafe { *(bytes.add(BUFFER_LIST_FIRST + i * BUFFER_SIZE + 4) as *const u32) };
        mem().write_u32(guest + 4 + i as u32 * GUEST_BUFFER_STRIDE + 4, size);
    }
    Some(result)
}

/// Registers every 32-bit AudioToolbox C function stand-in.
pub fn register() {
    register_all(host_functions! {
        "AudioComponentFindNext" => fn(after: Handle, description: Ptr) -> Handle;
        "AudioComponentGetDescription" => fn(component: Handle, description: Ptr) -> I32;
        "AudioUnitInitialize" => fn(unit: Handle) -> I32;
        "AudioUnitUninitialize" => fn(unit: Handle) -> I32;
        "AUGraphOpen" => fn(graph: Handle) -> I32;
        "AUGraphInitialize" => fn(graph: Handle) -> I32;
        "AUGraphUpdate" => fn(graph: Handle) -> I32;
        "AUGraphUninitialize" => fn(graph: Handle) -> I32;
        "AUGraphClose" => fn(graph: Handle) -> I32;
        "AUGraphIsRunning" => fn(graph: Handle, running: Ptr) -> I32;
        "AUGraphAddNode" => fn(graph: Handle, description: Ptr, node: Ptr) -> I32;
        "AUGraphConnectNodeInput" => fn(graph: Handle, from: I32, from_output: U32, to: I32, to_input: U32) -> I32;
        "CAShow" => fn(object: Handle);
        "AudioUnitGetProperty" => fn(unit: Handle, property: U32, scope: U32, element: U32, data: Ptr, size: Ptr) -> I32;
        "AudioUnitSetParameter" => fn(unit: Handle, parameter: U32, scope: U32, element: U32, value: F32, frames: U32) -> I32;
        "AudioUnitGetParameter" => fn(unit: Handle, parameter: U32, scope: U32, element: U32, value: Ptr) -> I32;
        "AudioFileGetPropertyInfo" => fn(file: Handle, property: U32, size: Ptr, writable: Ptr) -> I32;
        "AudioFileGetProperty" => fn(file: Handle, property: U32, size: Ptr, data: Ptr) -> I32;
        "AudioFileReadBytes" => fn(file: Handle, cache: Byte, start: I64, bytes: Ptr, out: Ptr) -> I32;
        "AudioFileReadPacketData" => fn(file: Handle, cache: Byte, bytes: Ptr, descriptions: Ptr, start: I64, packets: Ptr, out: Ptr) -> I32;
        "AudioFileReadPackets" => fn(file: Handle, cache: Byte, bytes: Ptr, descriptions: Ptr, start: I64, packets: Ptr, out: Ptr) -> I32;
        "ExtAudioFileGetProperty" => fn(file: Handle, property: U32, size: Ptr, data: Ptr) -> I32;
        "ExtAudioFileSetProperty" => fn(file: Handle, property: U32, size: U32, data: Ptr) -> I32;
        "ExtAudioFileSeek" => fn(file: Handle, frame: I64) -> I32;
        "ExtAudioFileTell" => fn(file: Handle, out: Ptr) -> I32;
        "AudioSessionSetProperty" => fn(property: U32, size: U32, data: Ptr) -> I32;
        "AudioSessionSetActive" => fn(active: Byte) -> I32;
        "AudioServicesCreateSystemSoundID" => fn(url: Obj, out: Ptr) -> I32;
        "AudioServicesDisposeSystemSoundID" => fn(id: U32) -> I32;
        "AudioServicesPlaySystemSound" => fn(id: U32);
        "AudioServicesPlayAlertSound" => fn(id: U32);
    });
    let function = |name: &str, handler: Option<runtime::Handler>| {
        super::super::function(name, handler.expect(name));
    };
    // AudioFileOpenWithCallbacks(clientData, readProc, writeProc, getSizeProc, setSizeProc, typeHint, *file).
    function(
        "AudioFileOpenWithCallbacks",
        handler!(|uc, args| {
            let (client_data, read_proc, _write_proc, size_proc, _set_size_proc, hint, out) = (
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            type OpenCallbacks = unsafe extern "C" fn(usize, usize, usize, usize, usize, u32, *mut usize) -> i32;
            let Some(open) = host_fn!("AudioFileOpenWithCallbacks": OpenCallbacks) else {
                return super::no_host_function(uc, "AudioFileOpenWithCallbacks");
            };
            if read_proc == 0 || size_proc == 0 || out == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let key = NEXT_AUDIO_FILE_KEY.fetch_add(1, Ordering::Relaxed);
            AUDIO_FILE_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .get_or_insert_with(HashMap::new)
                .insert(key, (client_data, read_proc, size_proc));
            let result = open_into(out, |id| unsafe {
                open(
                    key,
                    audio_file_read_trampoline as usize,
                    0,
                    audio_file_size_trampoline as usize,
                    0,
                    hint,
                    id,
                )
            });
            AUDIO_FILE_CALLBACKS
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_mut()
                .and_then(|table| table.remove(&key));
            result
        }),
    );
    // AudioFileOpenURL(url, permissions, typeHint, *file).
    function(
        "AudioFileOpenURL",
        handler!(|uc, args| {
            let (url, permissions, hint, out) = (object_to_host(args.u32()), args.u32() as i8, args.u32(), args.u32());
            let Some(open) = host_fn!("AudioFileOpenURL": unsafe extern "C" fn(usize, i8, u32, *mut usize) -> i32)
            else {
                return super::no_host_function(uc, "AudioFileOpenURL");
            };
            open_into(out, |id| unsafe { open(url, permissions, hint, id) })
        }),
    );
    // ExtAudioFileOpenURL(url, *file).
    function(
        "ExtAudioFileOpenURL",
        handler!(|uc, args| {
            let (url, out) = (object_to_host(args.u32()), args.u32());
            let Some(open) = host_fn!("ExtAudioFileOpenURL": unsafe extern "C" fn(usize, *mut usize) -> i32) else {
                return super::no_host_function(uc, "ExtAudioFileOpenURL");
            };
            open_into(out, |id| unsafe { open(url, id) })
        }),
    );
    function(
        "AudioFileClose",
        handler!(|_uc, args| {
            let id = forget_handle(args.u32());
            let close = host_fn!("AudioFileClose": unsafe extern "C" fn(usize) -> i32);
            Ret::U32(close.map_or(AUDIO_PARAM_ERROR, |close| unsafe { close(id) }) as u32)
        }),
    );
    function(
        "ExtAudioFileDispose",
        handler!(|_uc, args| {
            let id = forget_handle(args.u32());
            let dispose = host_fn!("ExtAudioFileDispose": unsafe extern "C" fn(usize) -> i32);
            Ret::U32(dispose.map_or(AUDIO_PARAM_ERROR, |dispose| unsafe { dispose(id) }) as u32)
        }),
    );
    function(
        "ExtAudioFileWrite",
        handler!(|uc, args| {
            let (id, frames, list) = (handle_to_host(args.u32()), args.u32(), args.u32());
            let Some(write) = host_fn!("ExtAudioFileWrite": unsafe extern "C" fn(usize, u32, usize) -> i32) else {
                return super::no_host_function(uc, "ExtAudioFileWrite");
            };
            let status = with_host_buffer_list(list, |host_list| unsafe { write(id, frames, host_list) })
                .unwrap_or(AUDIO_PARAM_ERROR);
            Ret::U32(status as u32)
        }),
    );
    function(
        "ExtAudioFileWriteAsync",
        handler!(|uc, args| {
            let (id, frames, list) = (handle_to_host(args.u32()), args.u32(), args.u32());
            let Some(write) = host_fn!("ExtAudioFileWriteAsync": unsafe extern "C" fn(usize, u32, usize) -> i32) else {
                return super::no_host_function(uc, "ExtAudioFileWriteAsync");
            };
            if frames == 0 && list == 0 {
                return Ret::U32(unsafe { write(id, 0, 0) } as u32);
            }
            let status = with_host_buffer_list(list, |host_list| unsafe { write(id, frames, host_list) })
                .unwrap_or(AUDIO_PARAM_ERROR);
            Ret::U32(status as u32)
        }),
    );
    function(
        "AudioConverterConvertComplexBuffer",
        handler!(|uc, args| {
            let (converter, frames, input_list, output_list) =
                (handle_to_host(args.u32()), args.u32(), args.u32(), args.u32());
            let Some(convert) =
                host_fn!("AudioConverterConvertComplexBuffer": unsafe extern "C" fn(usize, u32, usize, usize) -> i32)
            else {
                return super::no_host_function(uc, "AudioConverterConvertComplexBuffer");
            };
            let status = with_host_buffer_list(input_list, |host_in| {
                with_host_buffer_list(output_list, |host_out| unsafe {
                    convert(converter, frames, host_in, host_out)
                })
                .unwrap_or(AUDIO_PARAM_ERROR)
            })
            .unwrap_or(AUDIO_PARAM_ERROR);
            Ret::U32(status as u32)
        }),
    );
    // ExtAudioFileRead(file, *frames, AudioBufferList*).
    function(
        "ExtAudioFileRead",
        handler!(|uc, args| {
            let (id, frames, list) = (handle_to_host(args.u32()), args.u32(), args.u32());
            let Some(read) = host_fn!("ExtAudioFileRead": unsafe extern "C" fn(usize, *mut u32, *mut u8) -> i32) else {
                return super::no_host_function(uc, "ExtAudioFileRead");
            };
            let status = with_host_buffer_list(list, |host| unsafe {
                read(id, mem().host_or_null(frames) as *mut u32, host as *mut u8)
            });
            Ret::U32(status.unwrap_or(AUDIO_PARAM_ERROR) as u32)
        }),
    );
    // AudioSessionInitialize(runLoop, mode, listener, data): the game's
    // interruption listener is handed to the host as `guest_interruption`
    // with its own data, so an interruption runs the game's code.
    function(
        "AudioSessionInitialize",
        handler!(|uc, args| {
            let (_run_loop, _mode, listener, data) = (args.u32(), args.u32(), args.u32(), args.u32());
            let Some(initialize) =
                host_fn!("AudioSessionInitialize": unsafe extern "C" fn(usize, usize, usize, usize) -> i32)
            else {
                return super::no_host_function(uc, "AudioSessionInitialize");
            };
            let (host_listener, host_data) = if listener == 0 {
                (0, 0)
            } else {
                (guest_interruption as usize, guest_render_for(listener, data))
            };
            Ret::U32(unsafe { initialize(0, 0, host_listener, host_data) } as u32)
        }),
    );
    for name in [
        "AudioSessionAddPropertyListener",
        "AudioSessionRemovePropertyListenerWithUserData",
    ] {
        function(name, handler!(|_uc, _args| Ret::U32(0)));
    }
    // AudioSessionGetProperty(id, *size, data): route and route-description values are CF objects.
    function(
        "AudioSessionGetProperty",
        handler!(|uc, args| {
            let (property, size, data) = (args.u32(), args.u32(), args.u32());
            let Some(get) = host_fn!("AudioSessionGetProperty": unsafe extern "C" fn(u32, *mut u32, *mut u8) -> i32)
            else {
                return super::no_host_function(uc, "AudioSessionGetProperty");
            };
            if property != AUDIO_SESSION_ROUTE && property != AUDIO_SESSION_ROUTE_DESCRIPTION {
                return Ret::U32(
                    unsafe { get(property, mem().host_or_null(size) as *mut u32, mem().host_or_null(data)) } as u32,
                );
            }
            if size == 0 || data == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            if mem().read_u32(size) < 4 {
                return Ret::U32(AUDIO_SESSION_BAD_SIZE as u32);
            }
            let (mut object, mut length) = (0usize, std::mem::size_of::<usize>() as u32);
            let status = unsafe { get(property, &mut length, &mut object as *mut usize as *mut u8) };
            if status == 0 {
                mem().write_u32(data, object_to_guest(object));
                mem().write_u32(size, 4);
            }
            Ret::U32(status as u32)
        }),
    );
    // AudioComponentInstanceNew(component, *unit).
    function(
        "AudioComponentInstanceNew",
        handler!(|uc, args| {
            let (component, out) = (handle_to_host(args.u32()), args.u32());
            let Some(new) = host_fn!("AudioComponentInstanceNew": unsafe extern "C" fn(usize, *mut usize) -> i32)
            else {
                return super::no_host_function(uc, "AudioComponentInstanceNew");
            };
            open_into(out, |unit| unsafe { new(component, unit) })
        }),
    );
    // Starting may open the sound device; stopping and disposing wait for a
    // render call in progress, which may be waiting for the guest lock: all
    // let go of it meanwhile. Disposing forgets the handle first, so no other
    // game thread uses it while the host disposes.
    macro_rules! without_lock {
        ($name:literal, $forget:expr) => {
            function(
                $name,
                handler!(|uc, args| {
                    let guest = args.u32();
                    let Some(call) = host_fn!($name: unsafe extern "C" fn(usize) -> i32) else {
                        return super::no_host_function(uc, $name);
                    };
                    let host = if $forget {
                        forget_handle(guest)
                    } else {
                        handle_to_host(guest)
                    };
                    Ret::U32(runtime::without_gil(|| unsafe { call(host) }) as u32)
                }),
            )
        };
    }
    without_lock!("AudioOutputUnitStart", false);
    without_lock!("AudioOutputUnitStop", false);
    without_lock!("AudioComponentInstanceDispose", true);
    without_lock!("AUGraphStart", false);
    without_lock!("AUGraphStop", false);
    without_lock!("DisposeAUGraph", true);
    // AudioUnitSetProperty(unit, id, scope, element, data, size): the render
    // callback struct is two guest words; the host gets its own callback
    // that runs the game's (other properties hold no pointers).
    function(
        "AudioUnitSetProperty",
        handler!(|uc, args| {
            let (unit, id, scope, element, data, size) = (
                handle_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            let Some(set) =
                host_fn!("AudioUnitSetProperty": unsafe extern "C" fn(usize, u32, u32, u32, *const u8, u32) -> i32)
            else {
                return super::no_host_function(uc, "AudioUnitSetProperty");
            };
            if id != SET_RENDER_CALLBACK {
                return Ret::U32(unsafe { set(unit, id, scope, element, mem().host_or_null(data), size) } as u32);
            }
            if data == 0 || size < 8 {
                return Ret::U32(INVALID_PROPERTY_VALUE as u32);
            }
            let host = host_callback(data);
            Ret::U32(unsafe { set(unit, id, scope, element, host.as_ptr() as *const u8, 16) } as u32)
        }),
    );
    // NewAUGraph(*graph).
    function(
        "NewAUGraph",
        handler!(|uc, args| {
            let out = args.u32();
            let Some(new) = host_fn!("NewAUGraph": unsafe extern "C" fn(*mut usize) -> i32) else {
                return super::no_host_function(uc, "NewAUGraph");
            };
            open_into(out, |graph| unsafe { new(graph) })
        }),
    );
    // AUGraphNodeInfo(graph, node, *description, *unit): the unit as a handle.
    function(
        "AUGraphNodeInfo",
        handler!(|uc, args| {
            let (graph, node, description, out) =
                (handle_to_host(args.u32()), args.u32() as i32, args.u32(), args.u32());
            let Some(info) = host_fn!("AUGraphNodeInfo": unsafe extern "C" fn(usize, i32, *mut u32, *mut usize) -> i32)
            else {
                return super::no_host_function(uc, "AUGraphNodeInfo");
            };
            let mut unit = 0usize;
            let status = unsafe { info(graph, node, mem().host_or_null(description) as *mut u32, &mut unit) };
            if status == 0 && out != 0 {
                mem().write_u32(out, handle_to_guest(unit));
            }
            Ret::U32(status as u32)
        }),
    );
    // AUGraphSetNodeInputCallback(graph, node, bus, const AURenderCallbackStruct*).
    function(
        "AUGraphSetNodeInputCallback",
        handler!(|uc, args| {
            let (graph, node, bus, callback) = (handle_to_host(args.u32()), args.u32() as i32, args.u32(), args.u32());
            let Some(set) =
                host_fn!("AUGraphSetNodeInputCallback": unsafe extern "C" fn(usize, i32, u32, *const usize) -> i32)
            else {
                return super::no_host_function(uc, "AUGraphSetNodeInputCallback");
            };
            if callback == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let host = host_callback(callback);
            Ret::U32(unsafe { set(graph, node, bus, host.as_ptr()) } as u32)
        }),
    );
    // AudioUnitRender(unit, *flags, stamp, bus, frames, list): buffers the
    // caller leaves empty (the unit is to supply them) get this thread's
    // guest scratch, as the host's own would be out of the game's reach.
    function(
        "AudioUnitRender",
        handler!(|uc, args| {
            let (unit, flags, stamp, bus, frames, list) = (
                handle_to_host(args.u32()),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
                args.u32(),
            );
            let Some(render) =
                host_fn!("AudioUnitRender": unsafe extern "C" fn(usize, *mut u32, *const u8, u32, u32, *mut u8) -> i32)
            else {
                return super::no_host_function(uc, "AudioUnitRender");
            };
            if list == 0 {
                return Ret::U32(AUDIO_PARAM_ERROR as u32);
            }
            let memory = mem();
            let at = |index: u32| list + 4 + GUEST_BUFFER_STRIDE * index;
            let empty: Vec<(u32, u32)> = (0..memory.read_u32(list))
                .filter(|&index| memory.read_u32(at(index) + 8) == 0)
                .map(|index| {
                    let channels = u64::from(memory.read_u32(at(index)).max(1));
                    let asked = (u64::from(frames) * channels * 4).min(MAX_RENDER_BYTES);
                    (
                        index,
                        asked
                            .max(u64::from(memory.read_u32(at(index) + 4)))
                            .min(MAX_RENDER_BYTES) as u32,
                    )
                })
                .collect();
            let total: u64 = empty.iter().map(|entry| (u64::from(entry.1) + 7) & !7).sum();
            if total > u64::from(u32::MAX) {
                return Ret::U32(AUDIO_MEM_FULL_ERROR as u32);
            }
            let total = total as u32;
            if total > 0 {
                let mut scratch = alloc_input_scratch(total);
                if scratch == 0 {
                    return Ret::U32(AUDIO_MEM_FULL_ERROR as u32);
                }
                for &(index, size) in &empty {
                    memory.write_u32(at(index) + 4, size);
                    memory.write_u32(at(index) + 8, scratch);
                    scratch += (size + 7) & !7;
                }
            }
            let status = with_host_buffer_list(list, |host| unsafe {
                render(
                    unit,
                    memory.host_or_null(flags) as *mut u32,
                    memory.host_or_null(stamp),
                    bus,
                    frames,
                    host as *mut u8,
                )
            });
            Ret::U32(status.unwrap_or(AUDIO_PARAM_ERROR) as u32)
        }),
    );
}

/// Opens a host resource through `open` and writes its guest handle to `out`.
fn open_into(out: u32, open: impl FnOnce(*mut usize) -> i32) -> Ret {
    let mut id = 0usize;
    let status = open(&mut id);
    if out != 0 {
        mem().write_u32(out, if status == 0 { handle_to_guest(id) } else { 0 });
    }
    Ret::U32(status as u32)
}

extern "C" fn audio_file_read_trampoline(
    key: usize,
    position: i64,
    request_count: u32,
    buffer: *mut u8,
    actual_count: *mut u32,
) -> i32 {
    let entry = AUDIO_FILE_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some((client_data, read_proc, _)) = entry else {
        return AUDIO_PARAM_ERROR;
    };
    let _gil = runtime::hold_gil();
    let guest_buffer = super::super::alloc(request_count.max(1));
    let guest_actual = super::super::alloc(4);
    if guest_buffer == 0 || guest_actual == 0 {
        if guest_buffer != 0 {
            super::super::free(guest_buffer);
        }
        if guest_actual != 0 {
            super::super::free(guest_actual);
        }
        return AUDIO_MEM_FULL_ERROR;
    }
    mem().write_u32(guest_actual, 0);
    let uc = runtime::engine();
    let call_args = [
        Arg::Word(client_data),
        Arg::Pair(position as u64),
        Arg::Word(request_count),
        Arg::Word(guest_buffer),
        Arg::Word(guest_actual),
    ];
    let status = match runtime::call_guest_with(uc, read_proc, &call_args) {
        Ok(value) => value as u32 as i32,
        Err(_) => AUDIO_PARAM_ERROR,
    };
    let got = mem().read_u32(guest_actual).min(request_count);
    if !actual_count.is_null() {
        unsafe { *actual_count = got };
    }
    if got > 0 && !buffer.is_null() {
        let memory = mem();
        let bytes = memory.bytes(guest_buffer, got as usize);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, got as usize) };
    }
    super::super::free(guest_buffer);
    super::super::free(guest_actual);
    status
}

extern "C" fn audio_file_size_trampoline(key: usize) -> i64 {
    let entry = AUDIO_FILE_CALLBACKS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&key).copied());
    let Some((client_data, _, size_proc)) = entry else {
        return 0;
    };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    super::super::call(uc, size_proc, &[client_data]).map_or(0, |value| value as i64)
}
