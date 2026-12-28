//! OpenAL 1.1 stand-in state, constants, and C ABI symbol registration.
//!
//! Used by `fw::register` and `sound::mix` so OpenAL sources mix into the shared stereo output
//! stream and pause with the app. Uses `buffers`, `sources`, `listener`, `context`, `mixer`, and
//! `loader::symbols`.
//!
//! Main parts, in order: submodules and `mix` re-export, OpenAL/ALC constants, shared state types
//! (`Samples`, `Source`, `Listener`, `State`), `register()`, and internal state helpers.

mod buffers;
mod context;
mod listener;
mod mixer;
mod more_calls;
mod sources;

#[cfg(feature = "own_tests")]
mod openal_tests;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::loader::symbols::Registry;

pub use mixer::mix;

// Errors
pub(super) const AL_NO_ERROR: i32 = 0;
pub(super) const AL_INVALID_NAME: i32 = 0xA001;
pub(super) const AL_INVALID_ENUM: i32 = 0xA002;
pub(super) const AL_INVALID_VALUE: i32 = 0xA003;
pub(super) const AL_INVALID_OPERATION: i32 = 0xA004;

// Source and listener properties
pub(super) const AL_SOURCE_RELATIVE: i32 = 0x202;
pub(super) const AL_CONE_INNER_ANGLE: i32 = 0x1001;
pub(super) const AL_CONE_OUTER_ANGLE: i32 = 0x1002;
pub(super) const AL_PITCH: i32 = 0x1003;
pub(super) const AL_POSITION: i32 = 0x1004;
pub(super) const AL_DIRECTION: i32 = 0x1005;
pub(super) const AL_VELOCITY: i32 = 0x1006;
pub(super) const AL_LOOPING: i32 = 0x1007;
pub(super) const AL_BUFFER: i32 = 0x1009;
pub(super) const AL_GAIN: i32 = 0x100A;
pub(super) const AL_MIN_GAIN: i32 = 0x100D;
pub(super) const AL_MAX_GAIN: i32 = 0x100E;
pub(super) const AL_ORIENTATION: i32 = 0x100F;
pub(super) const AL_SOURCE_STATE: i32 = 0x1010;
pub(super) const AL_INITIAL: i32 = 0x1011;
pub(super) const AL_PLAYING: i32 = 0x1012;
pub(super) const AL_PAUSED: i32 = 0x1013;
pub(super) const AL_STOPPED: i32 = 0x1014;
pub(super) const AL_BUFFERS_QUEUED: i32 = 0x1015;
pub(super) const AL_BUFFERS_PROCESSED: i32 = 0x1016;
pub(super) const AL_REFERENCE_DISTANCE: i32 = 0x1020;
pub(super) const AL_ROLLOFF_FACTOR: i32 = 0x1021;
pub(super) const AL_CONE_OUTER_GAIN: i32 = 0x1022;
pub(super) const AL_MAX_DISTANCE: i32 = 0x1023;
pub(super) const AL_SEC_OFFSET: i32 = 0x1024;
pub(super) const AL_SAMPLE_OFFSET: i32 = 0x1025;
pub(super) const AL_BYTE_OFFSET: i32 = 0x1026;
pub(super) const AL_SOURCE_TYPE: i32 = 0x1027;
pub(super) const AL_STATIC: i32 = 0x1028;
pub(super) const AL_STREAMING: i32 = 0x1029;
pub(super) const AL_UNDETERMINED: i32 = 0x1030;

// Buffer formats and properties
pub(super) const AL_FORMAT_MONO8: i32 = 0x1100;
pub(super) const AL_FORMAT_MONO16: i32 = 0x1101;
pub(super) const AL_FORMAT_STEREO8: i32 = 0x1102;
pub(super) const AL_FORMAT_STEREO16: i32 = 0x1103;
pub(super) const AL_FREQUENCY: i32 = 0x2001;
pub(super) const AL_BITS: i32 = 0x2002;
pub(super) const AL_CHANNELS: i32 = 0x2003;
pub(super) const AL_SIZE: i32 = 0x2004;

// Strings and global state
pub(super) const AL_VENDOR: i32 = 0xB001;
pub(super) const AL_VERSION: i32 = 0xB002;
pub(super) const AL_RENDERER: i32 = 0xB003;
pub(super) const AL_EXTENSIONS: i32 = 0xB004;
pub(super) const AL_DOPPLER_FACTOR: i32 = 0xC000;
pub(super) const AL_SPEED_OF_SOUND: i32 = 0xC003;
pub(super) const AL_DISTANCE_MODEL: i32 = 0xD000;
pub(super) const AL_INVERSE_DISTANCE: i32 = 0xD001;
pub(super) const AL_INVERSE_DISTANCE_CLAMPED: i32 = 0xD002;
pub(super) const AL_LINEAR_DISTANCE: i32 = 0xD003;
pub(super) const AL_LINEAR_DISTANCE_CLAMPED: i32 = 0xD004;
pub(super) const AL_EXPONENT_DISTANCE: i32 = 0xD005;
pub(super) const AL_EXPONENT_DISTANCE_CLAMPED: i32 = 0xD006;

// ALC
pub(super) const ALC_MAJOR_VERSION: i32 = 0x1000;
pub(super) const ALC_MINOR_VERSION: i32 = 0x1001;
pub(super) const ALC_ATTRIBUTES_SIZE: i32 = 0x1002;
pub(super) const ALC_ALL_ATTRIBUTES: i32 = 0x1003;
pub(super) const ALC_DEFAULT_DEVICE_SPECIFIER: i32 = 0x1004;
pub(super) const ALC_DEVICE_SPECIFIER: i32 = 0x1005;
pub(super) const ALC_EXTENSIONS: i32 = 0x1006;
pub(super) const ALC_FREQUENCY: i32 = 0x1007;
pub(super) const ALC_INVALID_DEVICE: i32 = 0xA001;
pub(super) const ALC_INVALID_CONTEXT: i32 = 0xA002;
pub(super) const ALC_INVALID_ENUM: i32 = 0xA003;

pub(super) static STATE: Mutex<Option<Devices>> = Mutex::new(None);

/// Samples of one OpenAL buffer stored as floats (interleaved when stereo).
pub(super) struct Samples {
    pub(super) data: Vec<f32>,
    pub(super) channels: usize,
    pub(super) rate: f64,
    pub(super) bits: i32,
}

impl Samples {
    pub(super) fn frames(&self) -> usize {
        self.data.len() / self.channels
    }
}

#[derive(Clone)]
pub(super) struct Source {
    pub(super) state: i32,
    pub(super) gain: f32,
    pub(super) min_gain: f32,
    pub(super) max_gain: f32,
    pub(super) pitch: f32,
    pub(super) looping: bool,
    pub(super) relative: bool,
    pub(super) position: [f32; 3],
    pub(super) velocity: [f32; 3],
    pub(super) direction: [f32; 3],
    pub(super) reference_distance: f32,
    pub(super) rolloff: f32,
    pub(super) max_distance: f32,
    pub(super) cone: [f32; 3],
    pub(super) source_type: i32,
    /// Buffers in play order; `current` is playing and earlier entries are processed.
    pub(super) queue: VecDeque<u32>,
    pub(super) current: usize,
    /// Position in the current buffer, in its frames.
    pub(super) offset: f64,
}

impl Default for Source {
    fn default() -> Self {
        Source {
            state: AL_INITIAL,
            gain: 1.0,
            min_gain: 0.0,
            max_gain: 1.0,
            pitch: 1.0,
            looping: false,
            relative: false,
            position: [0.0; 3],
            velocity: [0.0; 3],
            direction: [0.0; 3],
            reference_distance: 1.0,
            rolloff: 1.0,
            max_distance: f32::MAX,
            cone: [360.0, 360.0, 0.0],
            source_type: AL_UNDETERMINED,
            queue: VecDeque::new(),
            current: 0,
            offset: 0.0,
        }
    }
}

pub(super) struct Listener {
    pub(super) position: [f32; 3],
    pub(super) velocity: [f32; 3],
    pub(super) at: [f32; 3],
    pub(super) up: [f32; 3],
    pub(super) gain: f32,
}

#[derive(Default)]
pub(super) struct Devices {
    pub(super) devices: HashMap<usize, Device>,
    pub(super) current: usize,
    without_context: Context,
    unused_device: Device,
}

#[derive(Default)]
pub(super) struct Device {
    pub(super) contexts: HashMap<usize, Context>,
    pub(super) buffers: HashMap<u32, Arc<Samples>>,
}

pub(super) struct Context {
    pub(super) suspended: bool,
    pub(super) sources: HashMap<u32, Source>,
    pub(super) listener: Listener,
    pub(super) distance_model: i32,
    pub(super) doppler: f32,
    pub(super) speed_of_sound: f32,
    pub(super) error: i32,
}

impl Default for Context {
    fn default() -> Self {
        Self {
            suspended: false,
            sources: HashMap::new(),
            listener: Listener {
                position: [0.0; 3],
                velocity: [0.0; 3],
                at: [0.0, 0.0, -1.0],
                up: [0.0, 1.0, 0.0],
                gain: 1.0,
            },
            distance_model: AL_INVERSE_DISTANCE_CLAMPED,
            doppler: 1.0,
            speed_of_sound: 343.3,
            error: AL_NO_ERROR,
        }
    }
}

pub(super) struct State<'a> {
    pub(super) buffers: &'a mut HashMap<u32, Arc<Samples>>,
    pub(super) context: &'a mut Context,
    other_contexts: &'a HashMap<usize, Context>,
}

impl State<'_> {
    pub(super) fn fail(&mut self, error: i32) {
        if self.context.error == AL_NO_ERROR {
            self.context.error = error;
        }
    }

    pub(super) fn new_name(&mut self) -> u32 {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    pub(super) fn buffer_attached(&self, name: u32) -> bool {
        std::iter::once(&*self.context)
            .chain(self.other_contexts.values())
            .any(|context| context.sources.values().any(|source| source.queue.contains(&name)))
    }
}

/// Registers every OpenAL 1.1 and Apple ALC extension function in the symbol table.
pub fn register(registry: &mut Registry) {
    for (name, function) in functions() {
        registry.function(name, function);
    }
}

pub(super) fn with_devices<Output>(work: impl FnOnce(&mut Devices) -> Output) -> Output {
    let mut guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(guard.get_or_insert_with(Devices::default))
}

pub(super) fn with<Output>(work: impl FnOnce(&mut State<'_>) -> Output) -> Output {
    with_devices(|state| {
        let current = state.current;
        if let Some(device) = state
            .devices
            .values_mut()
            .find(|device| device.contexts.contains_key(&current))
        {
            if let Some(mut context) = device.contexts.remove(&current) {
                let result = work(&mut State {
                    buffers: &mut device.buffers,
                    context: &mut context,
                    other_contexts: &device.contexts,
                });
                device.contexts.insert(current, context);
                return result;
            }
        }
        work(&mut State {
            buffers: &mut state.unused_device.buffers,
            context: &mut state.without_context,
            other_contexts: &state.unused_device.contexts,
        })
    })
}

/// Runs `work` on a source by name, or records `AL_INVALID_NAME`.
pub(super) fn with_source(name: u32, work: impl FnOnce(&mut Source, &HashMap<u32, Arc<Samples>>)) {
    with(|state| match state.context.sources.get_mut(&name) {
        Some(source) => work(source, state.buffers),
        None => state.fail(AL_INVALID_NAME),
    })
}

/// Every OpenAL and ALC C entry point exposed here, paired with its Apple symbol name.
pub(super) fn functions() -> Vec<(&'static str, usize)> {
    let mut functions = vec![
        ("alGenBuffers", buffers::al_gen_buffers as usize),
        ("alDeleteBuffers", buffers::al_delete_buffers as usize),
        ("alIsBuffer", buffers::al_is_buffer as usize),
        ("alBufferData", buffers::al_buffer_data as usize),
        ("alBufferDataStatic", buffers::al_buffer_data_static as usize),
        ("alGetBufferi", buffers::al_get_bufferi as usize),
        ("alGetBufferf", buffers::al_get_bufferf as usize),
        ("alGenSources", sources::al_gen_sources as usize),
        ("alDeleteSources", sources::al_delete_sources as usize),
        ("alIsSource", sources::al_is_source as usize),
        ("alSourcef", sources::al_sourcef as usize),
        ("alSource3f", sources::al_source3f as usize),
        ("alSourcefv", sources::al_sourcefv as usize),
        ("alSourcei", sources::al_sourcei as usize),
        ("alSource3i", sources::al_source3i as usize),
        ("alSourceiv", sources::al_sourceiv as usize),
        ("alGetSourcei", sources::al_get_sourcei as usize),
        ("alGetSourcef", sources::al_get_sourcef as usize),
        ("alGetSource3f", sources::al_get_source3f as usize),
        ("alGetSourcefv", sources::al_get_sourcefv as usize),
        ("alGetSourceiv", sources::al_get_sourceiv as usize),
        ("alSourcePlay", sources::al_source_play as usize),
        ("alSourceStop", sources::al_source_stop as usize),
        ("alSourcePause", sources::al_source_pause as usize),
        ("alSourceRewind", sources::al_source_rewind as usize),
        ("alSourcePlayv", sources::al_source_playv as usize),
        ("alSourceStopv", sources::al_source_stopv as usize),
        ("alSourcePausev", sources::al_source_pausev as usize),
        ("alSourceRewindv", sources::al_source_rewindv as usize),
        ("alSourceQueueBuffers", sources::al_source_queue_buffers as usize),
        ("alSourceUnqueueBuffers", sources::al_source_unqueue_buffers as usize),
        ("alListenerf", listener::al_listenerf as usize),
        ("alListener3f", listener::al_listener3f as usize),
        ("alListenerfv", listener::al_listenerfv as usize),
        ("alListeneri", listener::al_listeneri as usize),
        ("alGetListenerf", listener::al_get_listenerf as usize),
        ("alGetListener3f", listener::al_get_listener3f as usize),
        ("alGetListenerfv", listener::al_get_listenerfv as usize),
        ("alDistanceModel", listener::al_distance_model as usize),
        ("alDopplerFactor", listener::al_doppler_factor as usize),
        ("alSpeedOfSound", listener::al_speed_of_sound as usize),
        ("alGetError", listener::al_get_error as usize),
        ("alGetInteger", listener::al_get_integer as usize),
        ("alGetFloat", listener::al_get_float as usize),
        ("alGetString", listener::al_get_string as usize),
        ("alIsExtensionPresent", listener::al_is_extension_present as usize),
        ("alGetEnumValue", listener::al_get_enum_value as usize),
        ("alGetProcAddress", listener::al_get_proc_address as usize),
        ("alcGetEnumValue", listener::alc_get_enum_value as usize),
        ("alcGetProcAddress", listener::alc_get_proc_address as usize),
        ("alcOpenDevice", context::alc_open_device as usize),
        ("alcCloseDevice", context::alc_close_device as usize),
        ("alcCreateContext", context::alc_create_context as usize),
        ("alcMakeContextCurrent", context::alc_make_context_current as usize),
        ("alcDestroyContext", context::alc_destroy_context as usize),
        ("alcProcessContext", context::alc_process_context as usize),
        ("alcSuspendContext", context::alc_suspend_context as usize),
        ("alcGetCurrentContext", context::alc_get_current_context as usize),
        ("alcGetContextsDevice", context::alc_get_contexts_device as usize),
        ("alcGetError", context::alc_get_error as usize),
        ("alcGetString", context::alc_get_string as usize),
        ("alcGetIntegerv", context::alc_get_integerv as usize),
        ("alcIsExtensionPresent", context::alc_is_extension_present as usize),
        (
            "alcMacOSXMixerOutputRate",
            context::alc_mac_os_x_mixer_output_rate as usize,
        ),
        (
            "alcMacOSXGetMixerOutputRate",
            context::alc_mac_os_x_get_mixer_output_rate as usize,
        ),
    ];
    functions.extend(more_calls::functions());
    functions
}
