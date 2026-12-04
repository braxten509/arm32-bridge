//! Android AAudio low-latency stereo output stream loaded dynamically via `libaaudio.so`.
//!
//! Used by `sound::start` and `sound::set_away` on Android targets to pull mixed stereo audio
//! directly from `sound::mix` and automatically recover when audio routes change. Uses `libc`
//! dynamic linking and `sound::{mix, OUT_RATE}`.
//!
//! Main parts, in order: AAudio option constants and stream statics, `Api` symbol table, public
//! `is_open()`/`close()`/`open()` controls, and private AAudio data/error callbacks.

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use super::{mix, OUT_RATE};

const STEREO_CHANNELS: i32 = 2;
const FORMAT_PCM_FLOAT: i32 = 2;
const PERFORMANCE_LOW_LATENCY: i32 = 12;
const USAGE_GAME: i32 = 14;
const INITIAL_RETRY_MILLIS: u64 = 200;
const MAX_RETRY_MILLIS: u64 = 2000;

/// Active AAudio stream handle (`0` when closed) and recovery-in-progress flag.
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static RECOVERING: AtomicBool = AtomicBool::new(false);

type Builder = usize;
type Stream = usize;

struct Api {
    create_builder: extern "C" fn(*mut Builder) -> i32,
    set_channels: extern "C" fn(Builder, i32),
    set_format: extern "C" fn(Builder, i32),
    set_performance: extern "C" fn(Builder, i32),
    set_usage: Option<extern "C" fn(Builder, i32)>,
    set_data_callback: extern "C" fn(Builder, extern "C" fn(Stream, usize, *mut f32, i32) -> i32, usize),
    set_error_callback: extern "C" fn(Builder, extern "C" fn(Stream, usize, i32), usize),
    open_stream: extern "C" fn(Builder, *mut Stream) -> i32,
    delete_builder: extern "C" fn(Builder) -> i32,
    start: extern "C" fn(Stream) -> i32,
    close: extern "C" fn(Stream) -> i32,
    sample_rate: extern "C" fn(Stream) -> i32,
}

pub(super) fn is_open() -> bool {
    CURRENT.load(Ordering::SeqCst) != 0
}

/// Stops and closes the output stream without triggering route-change recovery.
pub(super) fn close() {
    let stream = CURRENT.swap(0, Ordering::SeqCst);
    if stream != 0 {
        if let Some(api) = api() {
            (api.close)(stream);
        }
        crate::log!("sound: output closed while the app is away");
    }
}

/// Opens and starts an AAudio low-latency stereo output stream, returning `false` on failure.
pub(super) fn open() -> bool {
    let Some(api) = api() else {
        crate::log!("sound: no AAudio on this phone");
        return false;
    };
    let mut builder = 0;
    if (api.create_builder)(&mut builder) != 0 {
        return false;
    }
    (api.set_channels)(builder, STEREO_CHANNELS);
    (api.set_format)(builder, FORMAT_PCM_FLOAT);
    (api.set_performance)(builder, PERFORMANCE_LOW_LATENCY);
    if let Some(set_usage) = api.set_usage {
        set_usage(builder, USAGE_GAME);
    }
    (api.set_data_callback)(builder, on_data, 0);
    (api.set_error_callback)(builder, on_error, 0);
    let mut stream = 0;
    let opened = (api.open_stream)(builder, &mut stream);
    (api.delete_builder)(builder);
    if opened != 0 {
        crate::log!("sound: AAudio would not open (error {opened})");
        return false;
    }
    let rate = (api.sample_rate)(stream);
    if rate > 0 {
        OUT_RATE.store(rate as u32, Ordering::Relaxed);
    }
    CURRENT.store(stream, Ordering::SeqCst);
    if (api.start)(stream) != 0 {
        CURRENT.store(0, Ordering::SeqCst);
        (api.close)(stream);
        crate::log!("sound: AAudio would not start");
        return false;
    }
    crate::log!("sound: playing through AAudio at {rate} Hz");
    true
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let library = libc::dlopen(c"libaaudio.so".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return None;
        }
        let find = |name: &CStr| {
            let symbol = libc::dlsym(library, name.as_ptr());
            (!symbol.is_null()).then_some(symbol as usize)
        };
        Some(Api {
            create_builder: std::mem::transmute(find(c"AAudio_createStreamBuilder")?),
            set_channels: std::mem::transmute(find(c"AAudioStreamBuilder_setChannelCount")?),
            set_format: std::mem::transmute(find(c"AAudioStreamBuilder_setFormat")?),
            set_performance: std::mem::transmute(find(c"AAudioStreamBuilder_setPerformanceMode")?),
            set_usage: find(c"AAudioStreamBuilder_setUsage").map(|symbol| std::mem::transmute(symbol)),
            set_data_callback: std::mem::transmute(find(c"AAudioStreamBuilder_setDataCallback")?),
            set_error_callback: std::mem::transmute(find(c"AAudioStreamBuilder_setErrorCallback")?),
            open_stream: std::mem::transmute(find(c"AAudioStreamBuilder_openStream")?),
            delete_builder: std::mem::transmute(find(c"AAudioStreamBuilder_delete")?),
            start: std::mem::transmute(find(c"AAudioStream_requestStart")?),
            close: std::mem::transmute(find(c"AAudioStream_close")?),
            sample_rate: std::mem::transmute(find(c"AAudioStream_getSampleRate")?),
        })
    })
    .as_ref()
}

extern "C" fn on_data(_stream: Stream, _user: usize, data: *mut f32, frames: i32) -> i32 {
    if !data.is_null() && frames > 0 {
        let out = unsafe { std::slice::from_raw_parts_mut(data, frames as usize * 2) };
        mix(out, OUT_RATE.load(Ordering::Relaxed));
    }
    0
}

/// Reopens the AAudio stream on a helper thread after an audio device disconnect or error.
extern "C" fn on_error(stream: Stream, _user: usize, error: i32) {
    if CURRENT
        .compare_exchange(stream, 0, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    crate::log!("sound: output stopped (AAudio {error}); opening it again");
    let _ = std::thread::Builder::new()
        .name("ios-sound-reopen".into())
        .spawn(move || {
            if let Some(api) = api() {
                (api.close)(stream);
            }
            if RECOVERING.swap(true, Ordering::SeqCst) {
                return;
            }
            loop {
                let mut wait = INITIAL_RETRY_MILLIS;
                loop {
                    std::thread::sleep(Duration::from_millis(wait));
                    if open() {
                        break;
                    }
                    wait = (wait * 2).min(MAX_RETRY_MILLIS);
                }
                RECOVERING.store(false, Ordering::SeqCst);
                // A new stream that already failed while this one finished
                // would have found a reopen running and left it to us.
                if CURRENT.load(Ordering::SeqCst) != 0 || RECOVERING.swap(true, Ordering::SeqCst) {
                    break;
                }
            }
        });
}
