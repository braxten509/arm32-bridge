//! Tests for 32-bit OpenAL, AudioToolbox, AudioUnit, and AUGraph bindings.
//!
//! Verifies OpenAL handle bridging, 32-bit `AudioBufferList` layout conversion, RemoteIO stream
//! format crossing, guest render callbacks, GIL-timeout silence, caller-supplied output buffer
//! copying, `AUGraph` mixer inputs, `AudioUnitRender` scratch buffers, and sound-thread cleanup.
//!
//! Uses `super::{audio, handle_to_host, test_support}`, `arm32_bridge::engine::runtime`, and
//! `crate::apple::audio::sound`.
//!
//! Main parts, in order: the nine OpenAL and AudioToolbox tests, followed by local Thumb stub
//! and RemoteIO fixture helpers.

use arm32_bridge::engine::runtime::{self, mem};

use crate::apple::audio::sound;

use super::test_support::{alloc, call, setup};

#[own_test]
fn openal_device_and_context_are_guest_handles() {
    let (device, _) = call("alcOpenDevice", [0; 4], &[]);
    assert!(device != 0);
    let (context, _) = call("alcCreateContext", [device, 0, 0, 0], &[]);
    assert!(context != 0, "the host knew the device from its guest handle");
    assert_eq!(call("alcGetContextsDevice", [context, 0, 0, 0], &[]).0, device);
    let (version, _) = call("alGetString", [0xB002, 0, 0, 0], &[]);
    assert_eq!(mem().string(version), "1.1");
}

#[own_test]
fn audio_buffer_lists_use_the_32_bit_layout() {
    // { mNumberBuffers; { mNumberChannels, mDataByteSize, mData } ... } with 4-byte pointers.
    setup();
    let data = alloc(64);
    let list = alloc(4 + 12);
    mem().write_u32(list, 1);
    mem().write_u32(list + 4, 2);
    mem().write_u32(list + 8, 64);
    mem().write_u32(list + 12, data);
    super::audio::with_host_buffer_list(list, |host| unsafe {
        let host = host as *mut u8;
        assert_eq!(*(host as *const u32), 1);
        let buffer = host.add(8);
        assert_eq!(*(buffer as *const u32), 2);
        assert_eq!(*(buffer.add(4) as *const u32), 64);
        let bytes = *(buffer.add(8) as *const *mut u8);
        *bytes = 0x5A;
        *(buffer.add(4) as *mut u32) = 32;
    });
    assert_eq!(mem().read_u32(list + 8), 32, "the size the host wrote comes back");
    assert_eq!(mem().read_u8(data), 0x5A);
}

#[own_test]
fn audio_unit_structs_cross_from_32_bit() {
    let unit = remote_io_unit(22050.0, 1);
    let (format, size) = (alloc(40), alloc(4));
    mem().write_u32(size, 40);
    assert_eq!(call("AudioUnitGetProperty", [unit, 8, 1, 0], &[format, size]).0, 0);
    assert_eq!(f64::from_ne_bytes(mem().bytes(format, 8).try_into().unwrap()), 22050.0);
    assert_eq!(mem().read_u32(format + 8), four_cc(b"lpcm"));
    assert_eq!(mem().read_u32(format + 28), 1, "channels");
    assert_eq!(mem().read_u32(format + 32), 16, "bits");
    assert_eq!(call("AudioOutputUnitStop", [unit, 0, 0, 0], &[]).0, 0);
    assert_eq!(call("AudioComponentInstanceDispose", [unit, 0, 0, 0], &[]).0, 0);
}

#[own_test]
fn guest_render_callback_fills_the_host_buffer() {
    let unit = ramp_unit();
    let out = sound::render_input(super::handle_to_host(unit), 0, 64);
    assert_eq!(out, ramp(64));
    call("AudioComponentInstanceDispose", [unit, 0, 0, 0], &[]);
}

/// Verifies GIL-mode silence when another thread holds the guest lock past the render wait.
#[own_test(ignore)]
fn render_call_is_silent_while_the_guest_lock_is_kept() {
    let unit = super::handle_to_host(ramp_unit());
    assert!(!runtime::parallel(), "run with ARM32_PARALLEL=0 (test-pc.sh does)");
    // The keeper holds the lock until the render call is over (not longer:
    // the other GIL-mode tests run meanwhile).
    let ((held, holding), (over, wait_over)) = (std::sync::mpsc::channel(), std::sync::mpsc::channel::<()>());
    let keeper = std::thread::spawn(move || {
        let _gil = runtime::hold_gil();
        held.send(()).unwrap();
        // Ends early only in a hung run: a render that waits for the lock then runs game code.
        let _ = wait_over.recv_timeout(crate::apple::shared::test_gate::HANG_LIMIT);
    });
    holding.recv().unwrap();
    let out = sound::render_input(unit, 0, 64);
    // A render that waited has let the keeper give up already.
    let _ = over.send(());
    keeper.join().unwrap();
    assert!(
        out.iter().all(|&sample| sample == 0.0),
        "silence while the lock is kept"
    );
    // Holding it here: the other GIL-mode tests may be using it right now.
    let _gil = runtime::hold_gil();
    assert_eq!(
        sound::render_input(unit, 0, 64),
        ramp(64),
        "game code runs with the lock"
    );
}

#[own_test]
fn render_callback_with_its_own_buffer_hands_host_copy() {
    setup();
    let own = alloc(128);
    for i in 0..64u32 {
        mem().write_bytes(own + i * 2, &(i as i16).to_le_bytes());
    }
    // refCon -> { own buffer, the time stamp pointer the game was given }.
    let context = alloc(8);
    mem().write_u32(context, own);
    let code = thumb_code(&[
        0x9B01, // ldr r3, [sp, #4]   ioData
        0x6801, // ldr r1, [r0]       own buffer
        0x60D9, // str r1, [r3, #12]  mData = own buffer
        0x6042, // str r2, [r0, #4]   the stamp pointer
        0x2000, // movs r0, #0
        0x4770, // bx lr
    ]);
    let render = super::audio::guest_render_for(code, context);
    let mut list = host_list(128);
    let (mut flags, stamp) = (0u32, [0u8; 64]);
    let status = super::audio::guest_render(render, &mut flags, stamp.as_ptr(), 0, 64, list.as_mut_ptr() as *mut u8);
    assert_eq!(status, 0);
    let (size, data) = ((list[1] >> 32) as usize, list[2] as usize);
    let base = mem().host(0) as usize;
    assert!(
        !(base..base + (1 << 32)).contains(&data),
        "the host reads a copy, not guest memory another thread may reuse"
    );
    let samples = |data: usize| unsafe { std::slice::from_raw_parts(data as *const u8, 128) }.to_vec();
    assert_eq!(size, 128);
    assert_eq!(samples(data), mem().bytes(own, 128));
    mem().write_bytes(own, &[0; 128]);
    assert_ne!(
        samples(data),
        vec![0; 128],
        "the game reusing its buffer leaves the copy alone"
    );
    assert_eq!(
        mem().read_u32(context + 4) % 8,
        0,
        "AudioTimeStamp (doubles) is 8-aligned"
    );
}

/// Verifies the `AUGraph` route where a multichannel mixer input pulls from 32-bit game code.
#[own_test]
fn graph_pulls_its_mixer_input_from_game_code() {
    let out = alloc(4);
    assert_eq!(call("NewAUGraph", [out, 0, 0, 0], &[]).0, 0);
    let graph = mem().read_u32(out);
    assert_ne!(graph, 0);
    let description = alloc(20);
    for (i, word) in [four_cc(b"aumx"), four_cc(b"mcmx"), four_cc(b"appl"), 0, 0]
        .iter()
        .enumerate()
    {
        mem().write_u32(description + i as u32 * 4, *word);
    }
    assert_eq!(call("AUGraphAddNode", [graph, description, out, 0], &[]).0, 0);
    let node = mem().read_u32(out);
    let found = alloc(20);
    assert_eq!(call("AUGraphNodeInfo", [graph, node, found, out], &[]).0, 0);
    assert_eq!(mem().read_u32(found + 4), four_cc(b"mcmx"));
    let unit = mem().read_u32(out);
    assert_ne!(unit, 0);
    for name in ["AUGraphOpen", "AUGraphInitialize", "AUGraphStart"] {
        assert_eq!(call(name, [graph, 0, 0, 0], &[]).0, 0, "{name}");
    }
    set_format(unit, 2, 44100.0, 1);
    assert_eq!(
        call("AUGraphSetNodeInputCallback", [graph, node, 2, ramp_callback()], &[]).0,
        0
    );
    assert_eq!(sound::render_input(super::handle_to_host(unit), 2, 64), ramp(64));
    for name in ["AUGraphStop", "AUGraphUninitialize", "AUGraphClose", "DisposeAUGraph"] {
        assert_eq!(call(name, [graph, 0, 0, 0], &[]).0, 0, "{name}");
    }
}

/// Verifies `AudioUnitRender` supplies guest scratch memory when the caller leaves buffers null.
#[own_test]
fn audio_unit_render_gives_32_bit_callers_guest_buffers() {
    let unit = remote_io_unit(44100.0, 1);
    // Apple renders no unit that was never initialized.
    assert_eq!(call("AudioUnitInitialize", [unit, 0, 0, 0], &[]).0, 0);
    let (list, flags, stamp) = (alloc(16), alloc(4), alloc(64));
    for (i, word) in [1, 1, 0, 0].iter().enumerate() {
        mem().write_u32(list + i as u32 * 4, *word);
    }
    mem().write_u32(flags, 0);
    assert_eq!(call("AudioUnitRender", [unit, flags, stamp, 1], &[64, list]).0, 0);
    let (size, data) = (mem().read_u32(list + 8), mem().read_u32(list + 12));
    assert_ne!(data, 0, "a guest buffer");
    assert!(size >= 128, "{size} bytes for 64 frames");
    assert!(
        mem().bytes(data, size as usize).iter().all(|&byte| byte == 0),
        "silence"
    );
    assert_ne!(mem().read_u32(flags) & 16, 0, "kAudioUnitRenderAction_OutputIsSilence");
    call("AudioComponentInstanceDispose", [unit, 0, 0, 0], &[]);
}

/// Verifies a sound thread exiting releases its guest thread and engine slot.
#[own_test]
fn sound_thread_that_ends_gives_back_its_guest_thread() {
    let unit = super::handle_to_host(ramp_unit());
    let id = std::thread::spawn(move || {
        assert_eq!(sound::render_input(unit, 0, 64), ramp(64));
        let _gil = runtime::hold_gil();
        runtime::engine().get_data().id
    })
    .join()
    .unwrap();
    assert!(
        super::audio::retired_render_threads().contains(&id),
        "guest thread {id} given back"
    );
}

fn four_cc(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// Creates a RemoteIO audio unit with a 16-bit LPCM format on input element 0.
fn remote_io_unit(rate: f64, channels: u32) -> u32 {
    let description = alloc(20);
    for (i, word) in [four_cc(b"auou"), four_cc(b"rioc"), four_cc(b"appl"), 0, 0]
        .iter()
        .enumerate()
    {
        mem().write_u32(description + i as u32 * 4, *word);
    }
    let (component, _) = call("AudioComponentFindNext", [0, description, 0, 0], &[]);
    assert_ne!(component, 0, "RemoteIO found");
    let out = alloc(4);
    assert_eq!(call("AudioComponentInstanceNew", [component, out, 0, 0], &[]).0, 0);
    let unit = mem().read_u32(out);
    assert_ne!(unit, 0);
    set_format(unit, 0, rate, channels);
    unit
}

/// Configures a 16-bit LPCM stream format on input `element` of `unit`.
fn set_format(unit: u32, element: u32, rate: f64, channels: u32) {
    let format = alloc(40);
    mem().write_bytes(format, &rate.to_ne_bytes());
    for (i, word) in [four_cc(b"lpcm"), 0xC, 2 * channels, 1, 2 * channels, channels, 16, 0]
        .iter()
        .enumerate()
    {
        mem().write_u32(format + 8 + i as u32 * 4, *word);
    }
    // AudioUnitSetProperty(unit, kAudioUnitProperty_StreamFormat, input scope, element, format, 40).
    assert_eq!(call("AudioUnitSetProperty", [unit, 8, 1, element], &[format, 40]).0, 0);
}

/// Writes Thumb halfwords into guest memory and returns the Thumb entry address (bit 0 set).
fn thumb_code(code: &[u16]) -> u32 {
    let address = alloc(code.len() as u32 * 2);
    for (i, half) in code.iter().enumerate() {
        mem().write_bytes(address + i as u32 * 2, &half.to_le_bytes());
    }
    address | 1
}

/// Builds a guest `AURenderCallbackStruct` whose Thumb routine writes a 16-bit sample ramp.
fn ramp_callback() -> u32 {
    let code = thumb_code(&[
        0x9A01, // ldr r2, [sp, #4]   ioData
        0x9900, // ldr r1, [sp]       frames
        0x68D2, // ldr r2, [r2, #12]  mData
        0x2300, // movs r3, #0
        0x8013, // strh r3, [r2]
        0x3202, // adds r2, #2
        0x3301, // adds r3, #1
        0x428B, // cmp r3, r1
        0xDBFA, // blt (the strh)
        0x2000, // movs r0, #0
        0x4770, // bx lr
    ]);
    let callback = alloc(8);
    mem().write_u32(callback, code);
    mem().write_u32(callback + 4, 0x1234);
    callback
}

/// Creates a mono 16-bit RemoteIO unit wired to `ramp_callback`.
fn ramp_unit() -> u32 {
    let unit = remote_io_unit(44100.0, 1);
    assert_eq!(
        call("AudioUnitSetProperty", [unit, 23, 0, 0], &[ramp_callback(), 8]).0,
        0
    );
    unit
}

fn ramp(frames: usize) -> Vec<f32> {
    (0..frames).flat_map(|i| [i as f32 / 32768.0; 2]).collect()
}

/// Builds a host 64-bit `AudioBufferList` with one buffer of `size` bytes and a null data pointer.
fn host_list(size: u32) -> [u64; 4] {
    let mut list = [0u64; 4];
    list[0] = 1;
    list[1] = 1 | (size as u64) << 32;
    list
}
