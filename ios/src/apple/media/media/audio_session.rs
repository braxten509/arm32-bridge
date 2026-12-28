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
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple::shared::stubs::return_false;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

const DEFAULT_SAMPLE_RATE_HZ: f64 = 44_100.0;
/// Preferred and current I/O buffer duration: 512 frames at 44,100 Hz.
const DEFAULT_IO_BUFFER_SECONDS: f64 = 0.0116;
const DEFAULT_OUTPUT_CHANNELS: u32 = 2;
/// The volume Apple's recorded answers show for a session.
const DEFAULT_OUTPUT_VOLUME: f32 = 0.6;

const AUDIO_SESSION_STRING_CONSTANTS: &[(&str, &str)] = &[
    ("kAudioSessionInputRoute_BluetoothHFP", "MicrophoneBluetooth"),
    ("kAudioSessionInputRoute_BuiltInMic", "MicrophoneBuiltIn"),
    ("kAudioSessionInputRoute_HeadsetMic", "MicrophoneWired"),
    ("kAudioSessionInputRoute_LineIn", "LineIn"),
    ("kAudioSessionInputRoute_USBAudio", "USBInput"),
    ("kAudioSessionOutputRoute_AirPlay", "AirPlay"),
    ("kAudioSessionOutputRoute_BluetoothA2DP", "BluetoothA2DPOutput"),
    ("kAudioSessionOutputRoute_BluetoothHFP", "BluetoothHFPOutput"),
    ("kAudioSessionOutputRoute_BuiltInReceiver", "Receiver"),
    ("kAudioSessionOutputRoute_BuiltInSpeaker", "Speaker"),
    ("kAudioSessionOutputRoute_HDMI", "HDMIOutput"),
    ("kAudioSessionOutputRoute_Headphones", "Headphones"),
    ("kAudioSessionOutputRoute_LineOut", "LineOut"),
    ("kAudioSessionOutputRoute_USBAudio", "USBOutput"),
    (
        "kAudioSession_AudioRouteChangeKey_CurrentRouteDescription",
        "ActiveAudioRouteDidChange_NewDetailedRoute",
    ),
    (
        "kAudioSession_AudioRouteChangeKey_PreviousRouteDescription",
        "ActiveAudioRouteDidChange_OldDetailedRoute",
    ),
    (
        "kAudioSession_AudioRouteKey_ChannelDescriptions",
        "RouteDetailedDescription_ChannelDescriptions",
    ),
    ("kAudioSession_AudioRouteKey_Inputs", "RouteDetailedDescription_Inputs"),
    ("kAudioSession_AudioRouteKey_Name", "RouteDetailedDescription_Name"),
    (
        "kAudioSession_AudioRouteKey_Outputs",
        "RouteDetailedDescription_Outputs",
    ),
    ("kAudioSession_AudioRouteKey_Type", "RouteDetailedDescription_PortType"),
    ("kAudioSession_AudioRouteKey_UID", "RouteDetailedDescription_UID"),
    ("kAudioSession_ChannelDescriptionKey_ID", "ChannelDescription_ID"),
    ("kAudioSession_ChannelDescriptionKey_Name", "ChannelDescription_Name"),
    (
        "kAudioSession_DataSourceDescriptionKey_AvailableMicrophonePolarPatterns",
        "MicrophonePolarPatterns",
    ),
    ("kAudioSession_DataSourceDescriptionKey_ID", "DataSourceID"),
    (
        "kAudioSession_DataSourceDescriptionKey_MicrophoneOrientation",
        "MicrophoneOrientation",
    ),
    (
        "kAudioSession_DataSourceDescriptionKey_MicrophoneRegion",
        "MicrophoneRegion",
    ),
    ("kAudioSession_DataSourceDescriptionKey_Name", "DataSourceName"),
    (
        "kAudioSession_DataSourceDescriptionKey_SelectedMicrophonePolarPattern",
        "MicrophonePolarPattern",
    ),
    ("kAudioSession_InputSourceKey_Description", "input source name"),
    ("kAudioSession_InputSourceKey_ID", "input source ID"),
    (
        "kAudioSession_OutputDestinationKey_Description",
        "output destination name",
    ),
    ("kAudioSession_OutputDestinationKey_ID", "output destination ID"),
    ("kAudioSession_RouteAttributesKey_ID", "RouteID"),
    ("kAudioSession_RouteAttributesKey_Sources", "Sources"),
    ("kAudioSession_RouteAttributesKey_Type", "RouteType"),
    ("kAudioSession_RouteChangeKey_Reason", "OutputDeviceDidChange_Reason"),
    ("kAudioSession_RouteGroupDescriptionKey_ID", "AccessoryID"),
    ("kAudioSession_RouteGroupDescriptionKey_Routes", "Routes"),
];

type PropertyListenerMap = HashMap<u32, Vec<(usize, usize)>>;

/// The interruption listener given to `AudioSessionInitialize`: `(function, user_data)`.
static LISTENER: Mutex<Option<(usize, usize)>> = Mutex::new(None);
/// Property listeners keyed by property ID: `(function, user_data)`.
static PROPERTY_LISTENERS: Mutex<Option<PropertyListenerMap>> = Mutex::new(None);
/// Stored values from `AudioSessionSetProperty`.
static SESSION_PROPERTIES: Mutex<Option<HashMap<u32, Vec<u8>>>> = Mutex::new(None);
/// Whether the audio session is currently between interruption begin and end.
static INTERRUPTED: AtomicBool = AtomicBool::new(false);
static SESSION: OnceLock<Id> = OnceLock::new();

/// Registers the C `AudioSession*` functions, `AVAudioSession`, and session string constants.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioSessionInitialize", audio_session_initialize as usize);
    registry.function("AudioSessionGetProperty", audio_session_get_property as usize);
    registry.function("AudioSessionGetPropertySize", audio_session_get_property_size as usize);
    registry.function("AudioSessionSetProperty", audio_session_set_property as usize);
    registry.function(
        "AudioSessionAddPropertyListener",
        audio_session_add_property_listener as usize,
    );
    registry.function(
        "AudioSessionRemovePropertyListener",
        audio_session_remove_property_listener as usize,
    );
    registry.function(
        "AudioSessionRemovePropertyListenerWithUserData",
        audio_session_remove_property_listener_with_data as usize,
    );
    registry.function("AudioSessionSetActive", audio_session_set_active as usize);
    registry.function(
        "AudioSessionSetActiveWithFlags",
        audio_session_set_active_with_flags as usize,
    );
    for &(name, value) in AUDIO_SESSION_STRING_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }

    let session = define_class("AVAudioSession", "NSObject", 8);
    class_methods(session, &[("sharedInstance", session_shared as usize)]);
    methods(
        session,
        &[
            ("setCategory:error:", session_set_category as usize),
            ("setCategory:withOptions:error:", session_set_category_options as usize),
            ("setCategory:mode:options:error:", session_set_category_mode as usize),
            (
                "setCategory:mode:routeSharingPolicy:options:error:",
                session_set_category_policy as usize,
            ),
            ("category", session_category as usize),
            ("availableCategories", session_categories as usize),
            ("setActive:error:", session_set_active as usize),
            ("setActive:withOptions:error:", session_set_active_options as usize),
            ("setMode:error:", session_set_mode as usize),
            ("setPreferredSampleRate:error:", session_set_sample_rate as usize),
            (
                "setPreferredHardwareSampleRate:error:",
                session_set_sample_rate as usize,
            ),
            ("setPreferredIOBufferDuration:error:", session_set_io_buffer as usize),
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
        ("AVAudioSessionCategoryRecord", "AVAudioSessionCategoryRecord"),
        ("AVAudioSessionCategoryMultiRoute", "AVAudioSessionCategoryMultiRoute"),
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
    crate::apple::audio::sound::set_interrupted(began);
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
        string::hand_out("AVAudioSessionInterruptionTypeKey"),
        collections::number_int(began as i64),
    )];
    if !began {
        info.push((
            string::hand_out("AVAudioSessionInterruptionOptionKey"),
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

fn session_property_size(property_id: u32) -> Option<usize> {
    if let Some(length) = SESSION_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&property_id).map(Vec::len))
    {
        return Some(length);
    }
    Some(match &property_id.to_be_bytes() {
        b"othr" | b"aiav" | b"chic" | b"cmix" | b"duck" | b"igas" | b"cbuf" | b"chbd" | b"iobd" | b"choc" | b"cvol"
        | b"igsv" | b"acat" | b"mode" => 4,
        b"chsr" | b"hwsr" => 8,
        b"rout" | b"rdes" => std::mem::size_of::<Id>(),
        _ => return None,
    })
}

fn session_property_bytes(property_id: u32) -> Option<Vec<u8>> {
    if let Some(stored) = SESSION_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&property_id).cloned())
    {
        return Some(stored);
    }
    Some(match &property_id.to_be_bytes() {
        b"aiav" | b"chic" => u32::from(crate::apple::audio::microphone::present())
            .to_le_bytes()
            .to_vec(),
        b"othr" | b"cmix" | b"duck" | b"igas" => 0u32.to_le_bytes().to_vec(),
        // A phone with a microphone runs at the microphone's rate, as an iPhone does.
        b"chsr" | b"hwsr" => hardware_rate().to_le_bytes().to_vec(),
        b"cbuf" | b"chbd" | b"iobd" => (block_seconds() as f32).to_le_bytes().to_vec(),
        b"choc" => DEFAULT_OUTPUT_CHANNELS.to_le_bytes().to_vec(),
        b"cvol" | b"igsv" => DEFAULT_OUTPUT_VOLUME.to_le_bytes().to_vec(),
        b"acat" => four_byte_code(b"ambi").to_le_bytes().to_vec(),
        b"mode" => four_byte_code(b"dflt").to_le_bytes().to_vec(),
        b"rout" => super::audio_route::legacy_name().to_le_bytes().to_vec(),
        b"rdes" => super::audio_route::legacy_description().to_le_bytes().to_vec(),
        _ => return None,
    })
}

/// The hardware's rate: the open stream's; before one, the microphone's where there is one.
fn hardware_rate() -> f64 {
    let without = match crate::apple::audio::microphone::present() {
        true => crate::apple::audio::microphone::RATE,
        false => DEFAULT_SAMPLE_RATE_HZ,
    };
    crate::apple::audio::sound::output_timing().rate.unwrap_or(without)
}

/// The seconds of sound a block holds: the open stream's, whatever a game asked for.
fn block_seconds() -> f64 {
    let timing = crate::apple::audio::sound::output_timing();
    timing.block.unwrap_or(DEFAULT_IO_BUFFER_SECONDS)
}

/// Implements `AudioSessionGetProperty(property_id, *size, *data)`.
pub(super) extern "C" fn audio_session_get_property(property_id: u32, size: *mut u32, data: *mut u8) -> i32 {
    let Some(bytes) = session_property_bytes(property_id) else {
        let text: String = property_id.to_be_bytes().iter().map(|&byte| byte as char).collect();
        crate::log!("AudioSessionGetProperty '{text}': not known");
        return four_byte_code(b"pty?") as i32;
    };
    if !size.is_null() && !data.is_null() {
        unsafe {
            if (*size as usize) >= bytes.len() {
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
                *size = bytes.len() as u32;
            }
        }
    }
    0
}

extern "C" fn audio_session_get_property_size(property_id: u32, out_size: *mut u32) -> i32 {
    let Some(length) = session_property_size(property_id) else {
        return four_byte_code(b"pty?") as i32;
    };
    if !out_size.is_null() {
        unsafe { *out_size = length as u32 };
    }
    0
}

extern "C" fn audio_session_set_property(property_id: u32, size: u32, data: *const u8) -> i32 {
    if size > 0 && !data.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(data, size as usize) };
        SESSION_PROPERTIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(property_id, slice.to_vec());
    }
    0
}

extern "C" fn audio_session_add_property_listener(property_id: u32, listener: usize, user_data: usize) -> i32 {
    if listener != 0 {
        PROPERTY_LISTENERS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .entry(property_id)
            .or_default()
            .push((listener, user_data));
    }
    0
}

pub(super) fn notify_route_listeners(info: Id) {
    let property = four_byte_code(b"roch");
    let listeners = PROPERTY_LISTENERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&property).cloned())
        .unwrap_or_default();
    for (listener, context) in listeners {
        let callback: extern "C" fn(usize, u32, u32, *const Id) = unsafe { std::mem::transmute(listener) };
        callback(context, property, std::mem::size_of::<Id>() as u32, &info);
    }
}

extern "C" fn audio_session_remove_property_listener(property_id: u32) -> i32 {
    if let Some(table) = PROPERTY_LISTENERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.remove(&property_id);
    }
    0
}

extern "C" fn audio_session_remove_property_listener_with_data(
    property_id: u32,
    listener: usize,
    user_data: usize,
) -> i32 {
    if let Some(list) = PROPERTY_LISTENERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&property_id))
    {
        list.retain(|&entry| entry != (listener, user_data));
    }
    0
}

extern "C" fn audio_session_set_active(_active: u8) -> i32 {
    0
}

extern "C" fn audio_session_set_active_with_flags(_active: u8, _flags: u32) -> i32 {
    0
}

pub(super) extern "C" fn session_shared(_class: Class, _selector: Sel) -> Id {
    *SESSION.get_or_init(|| runtime::alloc_instance(runtime::class_named("AVAudioSession")))
}

extern "C" fn session_set_category(this: Id, _selector: Sel, category: Id, _error: usize) -> bool {
    property_set_held(this, "category", category);
    true
}

extern "C" fn session_set_category_options(
    this: Id,
    selector: Sel,
    category: Id,
    options: usize,
    error: usize,
) -> bool {
    property_set(this, "categoryOptions", options as u64);
    session_set_category(this, selector, category, error)
}

extern "C" fn session_set_category_mode(
    this: Id,
    selector: Sel,
    category: Id,
    mode: Id,
    options: usize,
    error: usize,
) -> bool {
    session_set_mode(this, selector, mode, error)
        && session_set_category_options(this, selector, category, options, error)
}

extern "C" fn session_set_category_policy(
    this: Id,
    selector: Sel,
    category: Id,
    mode: Id,
    _policy: usize,
    options: usize,
    error: usize,
) -> bool {
    session_set_category_mode(this, selector, category, mode, options, error)
}

extern "C" fn session_set_mode(this: Id, _: Sel, mode: Id, error: usize) -> bool {
    if error != 0 {
        unsafe { *(error as *mut Id) = 0 };
    }
    property_set_object(this, "mode", mode);
    true
}

extern "C" fn session_set_sample_rate(this: Id, _: Sel, rate: f64, error: usize) -> bool {
    if error != 0 {
        unsafe { *(error as *mut Id) = 0 };
    }
    if rate > 0.0 {
        property_set(this, "preferredSampleRate", rate.to_bits());
    }
    true
}

extern "C" fn session_set_io_buffer(this: Id, _: Sel, duration: f64, error: usize) -> bool {
    if error != 0 {
        unsafe { *(error as *mut Id) = 0 };
    }
    if duration > 0.0 {
        property_set(this, "preferredIOBufferDuration", duration.to_bits());
    }
    true
}

extern "C" fn session_categories(_this: Id, _: Sel) -> Id {
    const CATEGORIES: [&str; 6] = [
        "AVAudioSessionCategoryAmbient",
        "AVAudioSessionCategorySoloAmbient",
        "AVAudioSessionCategoryPlayback",
        "AVAudioSessionCategoryRecord",
        "AVAudioSessionCategoryPlayAndRecord",
        "AVAudioSessionCategoryMultiRoute",
    ];
    collections::array_autoreleased(&CATEGORIES.map(string::hand_out))
}

extern "C" fn session_category(this: Id, _selector: Sel) -> Id {
    property_get(this, "category").unwrap_or(0) as Id
}

extern "C" fn session_set_active(this: Id, _selector: Sel, active: u8, error: usize) -> bool {
    if error != 0 {
        unsafe { *(error as *mut Id) = 0 };
    }
    property_set(this, "active", u64::from(active != 0));
    true
}

extern "C" fn session_set_active_options(this: Id, selector: Sel, active: u8, _options: usize, error: usize) -> bool {
    session_set_active(this, selector, active, error)
}

/// Reports whether `AVAudioSession` is currently active in a recording-capable category.
pub(super) fn has_active_recording_session() -> bool {
    let Some(&session) = SESSION.get() else {
        return false;
    };
    property_get(session, "active").unwrap_or(0) != 0 && has_recording_category()
}

/// Whether the session's category is one that records.
pub(super) fn has_recording_category() -> bool {
    let Some(&session) = SESSION.get() else {
        return false;
    };
    let category_id = property_get(session, "category").unwrap_or(0) as Id;
    if category_id == 0 {
        return false;
    }
    matches!(
        string::get(category_id).as_str(),
        "AVAudioSessionCategoryRecord" | "AVAudioSessionCategoryPlayAndRecord"
    )
}

extern "C" fn sample_rate(_this: Id, _selector: Sel) -> f64 {
    crate::apple::audio::sound::output_rate() as f64
}

extern "C" fn io_buffer_duration(_this: Id, _selector: Sel) -> f64 {
    block_seconds()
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
