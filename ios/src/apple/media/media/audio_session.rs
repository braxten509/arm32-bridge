//! Apple C `AudioSession` functions, `AVAudioSession`, and audio-focus interruption delivery.
//!
//! Used by `super::register`, `crate::loader::android` (via `audio_interruption`), and
//! `super::media_tests`. Uses `crate::apple::shared::{object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::fw::{collections, foundation, runloop, string}`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: audio-session property constants and shared statics, `register`,
//! `audio_interruption`, test-visible interruption/property helpers, and private C and Objective-C
//! session handlers.

use crate::apple::core_data::collections;
use crate::apple::core_data::foundation;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::return_false;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

const DEFAULT_SAMPLE_RATE_HZ: f64 = 44_100.0;
/// Preferred and current I/O buffer duration: 512 frames at 44,100 Hz.
const DEFAULT_IO_BUFFER_SECONDS: f64 = 0.0116;
const DEFAULT_OUTPUT_CHANNELS: u32 = 2;
const DEFAULT_OUTPUT_VOLUME: f32 = 1.0;

/// The interruption listener given to `AudioSessionInitialize`: `(function, user_data)`.
static LISTENER: Mutex<Option<(usize, usize)>> = Mutex::new(None);
/// Whether the audio session is currently between interruption begin and end.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SESSION: OnceLock<Id> = OnceLock::new();

/// Registers the C `AudioSession*` functions, `AVAudioSession`, and session string constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioSessionInitialize", audio_session_initialize as usize);
    registry.function("AudioSessionGetProperty", audio_session_get_property as usize);
    registry.function("AudioSessionSetProperty", audio_session_ok_three as usize);
    registry.function("AudioSessionAddPropertyListener", audio_session_ok_three as usize);
    registry.function(
        "AudioSessionRemovePropertyListenerWithUserData",
        audio_session_ok_three as usize,
    );
    registry.function("AudioSessionSetActive", audio_session_set_active as usize);

    let session = define_class("AVAudioSession", "NSObject", 8);
    class_methods(session, &[("sharedInstance", session_shared as usize)]);
    methods(
        session,
        &[
            ("setCategory:error:", session_set_category as usize),
            ("setCategory:withOptions:error:", session_set_category_options as usize),
            ("category", session_category as usize),
            ("setActive:error:", yes_with_error as usize),
            ("setActive:withOptions:error:", yes_with_options_error as usize),
            ("setMode:error:", yes_with_error as usize),
            ("setPreferredSampleRate:error:", yes_with_double_error as usize),
            ("setPreferredHardwareSampleRate:error:", yes_with_double_error as usize),
            ("setPreferredIOBufferDuration:error:", yes_with_double_error as usize),
            ("isOtherAudioPlaying", return_false as usize),
            ("otherAudioPlaying", return_false as usize),
            ("secondaryAudioShouldBeSilencedHint", return_false as usize),
            ("sampleRate", sample_rate as usize),
            ("preferredSampleRate", sample_rate as usize),
            ("currentHardwareSampleRate", sample_rate as usize),
            ("IOBufferDuration", io_buffer_duration as usize),
            ("outputVolume", output_volume as usize),
            ("outputNumberOfChannels", output_channel_count as usize),
            ("setDelegate:", session_set_delegate as usize),
            ("delegate", session_delegate as usize),
        ],
    );
    for (name, value) in [
        ("AVAudioSessionCategoryAmbient", "AVAudioSessionCategoryAmbient"),
        ("AVAudioSessionCategorySoloAmbient", "AVAudioSessionCategorySoloAmbient"),
        ("AVAudioSessionCategoryPlayback", "AVAudioSessionCategoryPlayback"),
        (
            "AVAudioSessionCategoryPlayAndRecord",
            "AVAudioSessionCategoryPlayAndRecord",
        ),
        (
            "AVAudioSessionInterruptionNotification",
            "AVAudioSessionInterruptionNotification",
        ),
        ("AVAudioSessionInterruptionTypeKey", "AVAudioSessionInterruptionTypeKey"),
        (
            "AVAudioSessionInterruptionOptionKey",
            "AVAudioSessionInterruptionOptionKey",
        ),
    ] {
        registry.data(name, leak(string::make(value)));
    }
}

/// Posts an audio-session interruption begin or end from Android audio-focus changes.
///
/// Delivered on the main run loop, matching iOS. When ending an interruption, `should_resume`
/// tells the game whether playback may resume automatically.
pub fn audio_interruption(began: bool, should_resume: bool) {
    crate::log!("sound: interruption {}", if began { "began" } else { "ended" });
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        interrupt_now(began, should_resume)
    })));
}

pub(super) fn four_byte_code(code: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*code)
}

/// Delivers an audio interruption begin or end immediately on the current thread.
///
/// Matches iOS 6 order: first the C `AudioSessionInitialize` listener (`1` begin / `0` end),
/// then the `AVAudioSession` delegate (`beginInterruption`, `endInterruptionWithFlags:`, or
/// `endInterruption`), and finally `AVAudioSessionInterruptionNotification`.
///
/// Duplicate begin calls while already interrupted, or end calls without an active interruption,
/// are ignored.
pub(super) fn interrupt_now(began: bool, should_resume: bool) {
    if INTERRUPTED.swap(began, Ordering::SeqCst) == began {
        return;
    }
    let listener = *LISTENER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((function, data)) = listener {
        let call: extern "C" fn(usize, u32) = unsafe { std::mem::transmute(function) };
        call(data, began as u32);
    }
    let session = session_shared(0, 0);
    let delegate = property_get(session, "delegate").unwrap_or(0) as Id;
    if delegate != 0 {
        if began {
            if runtime::responds(delegate, "beginInterruption") {
                runtime::send(delegate, "beginInterruption", &[]);
            }
        } else if runtime::responds(delegate, "endInterruptionWithFlags:") {
            runtime::send(delegate, "endInterruptionWithFlags:", &[should_resume as usize]);
        } else if runtime::responds(delegate, "endInterruption") {
            runtime::send(delegate, "endInterruption", &[]);
        }
    }
    let mut info = vec![(
        string::make("AVAudioSessionInterruptionTypeKey"),
        collections::number_int(began as i64),
    )];
    if !began {
        info.push((
            string::make("AVAudioSessionInterruptionOptionKey"),
            collections::number_int(should_resume as i64),
        ));
    }
    foundation::post(
        "AVAudioSessionInterruptionNotification",
        session,
        collections::dictionary_from(&info),
    );
}

pub(super) extern "C" fn audio_session_initialize(_run_loop: usize, _mode: usize, listener: usize, data: usize) -> i32 {
    if listener != 0 {
        *LISTENER.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some((listener, data));
    }
    0
}

/// Implements `AudioSessionGetProperty(property_id, *size, *data)`.
pub(super) extern "C" fn audio_session_get_property(property_id: u32, size: *mut u32, data: *mut u8) -> i32 {
    unsafe {
        let write = |bytes: &[u8]| {
            if !size.is_null() && (*size as usize) >= bytes.len() && !data.is_null() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                *size = bytes.len() as u32;
            }
        };
        // Other audio playing, audio input (microphone) available: no.
        if property_id == four_byte_code(b"othr") || property_id == four_byte_code(b"aiav") {
            write(&0u32.to_le_bytes());
        } else if property_id == four_byte_code(b"chsr") {
            write(&DEFAULT_SAMPLE_RATE_HZ.to_le_bytes());
        } else if property_id == four_byte_code(b"cbuf") || property_id == four_byte_code(b"chbd") {
            write(&(DEFAULT_IO_BUFFER_SECONDS as f32).to_le_bytes());
        } else if property_id == four_byte_code(b"choc") {
            write(&DEFAULT_OUTPUT_CHANNELS.to_le_bytes());
        } else if property_id == four_byte_code(b"chic") {
            write(&0u32.to_le_bytes());
        } else if property_id == four_byte_code(b"acat") {
            write(&four_byte_code(b"ambi").to_le_bytes());
        } else if property_id == four_byte_code(b"rout") {
            write(&string::make("Speaker").to_le_bytes());
        } else {
            let text: String = property_id.to_be_bytes().iter().map(|&byte| byte as char).collect();
            crate::log!("AudioSessionGetProperty '{text}': not known");
            return four_byte_code(b"pty?") as i32;
        }
    }
    0
}

extern "C" fn audio_session_ok_three(_first: usize, _second: usize, _third: usize) -> i32 {
    0
}

extern "C" fn audio_session_set_active(_active: u8) -> i32 {
    0
}

extern "C" fn session_shared(_class: Class, _selector: Sel) -> Id {
    *SESSION.get_or_init(|| runtime::alloc_instance(runtime::class_named("AVAudioSession")))
}

extern "C" fn session_set_category(this: Id, _selector: Sel, category: Id, _error: usize) -> bool {
    property_set(this, "category", category as u64);
    true
}

extern "C" fn session_set_category_options(
    this: Id,
    selector: Sel,
    category: Id,
    _options: usize,
    error: usize,
) -> bool {
    session_set_category(this, selector, category, error)
}

extern "C" fn session_category(this: Id, _selector: Sel) -> Id {
    property_get(this, "category").unwrap_or(0) as Id
}

extern "C" fn yes_with_error(_this: Id, _selector: Sel, _value: usize, _error: usize) -> bool {
    true
}

extern "C" fn yes_with_options_error(_this: Id, _selector: Sel, _value: usize, _options: usize, _error: usize) -> bool {
    true
}

extern "C" fn yes_with_double_error(_this: Id, _selector: Sel, _value: f64, _error: usize) -> bool {
    true
}

extern "C" fn sample_rate(_this: Id, _selector: Sel) -> f64 {
    DEFAULT_SAMPLE_RATE_HZ
}

extern "C" fn io_buffer_duration(_this: Id, _selector: Sel) -> f64 {
    DEFAULT_IO_BUFFER_SECONDS
}

extern "C" fn output_volume(_this: Id, _selector: Sel) -> f32 {
    DEFAULT_OUTPUT_VOLUME
}

extern "C" fn output_channel_count(_this: Id, _selector: Sel) -> isize {
    DEFAULT_OUTPUT_CHANNELS as isize
}

/// Stores the session's `AVAudioSessionDelegate` without retaining it, matching Apple.
extern "C" fn session_set_delegate(this: Id, _selector: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn session_delegate(this: Id, _selector: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}
