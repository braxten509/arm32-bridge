//! Android AAudio low-latency stereo output stream loaded dynamically via `libaaudio.so`.
//!
//! Used by `sound::start` and `sound::set_away` on Android targets to pull mixed stereo audio
//! directly from `sound::mix` and automatically recover when audio routes change. Uses `libc`
//! dynamic linking and `sound::{mix, OUT_RATE}`.
//!
//! Main parts, in order: AAudio option constants and stream statics, `Api` symbol table, public
//! `is_open()`/`close()`/`open()` controls, and private AAudio data/error callbacks.

use std::cell::Cell;
use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use super::{is_interrupted, mix, Timing, OUT_RATE};

const STEREO_CHANNELS: i32 = 2;
const FORMAT_PCM_FLOAT: i32 = 2;
const PERFORMANCE_LOW_LATENCY: i32 = 12;
const USAGE_GAME: i32 = 14;
const INITIAL_RETRY_MILLIS: u64 = 200;
const MAX_RETRY_MILLIS: u64 = 2000;
/// The frames between two looks at the stream's delay.
const DELAY_LOOK_FRAMES: i64 = 4096;

/// Only the owner touches stream handles. Callbacks use a generation even if a handle is reused.
static CURRENT: AtomicUsize = AtomicUsize::new(0);
static AWAY: AtomicBool = AtomicBool::new(false);
static OWNER: OnceLock<std::thread::Thread> = OnceLock::new();
static SUBMITTED: AtomicI64 = AtomicI64::new(0);
static PRESENTED: AtomicI64 = AtomicI64::new(0);
static OBSERVE_PRESENTATION: AtomicBool = AtomicBool::new(false);
/// The frames the stream takes at a time.
static BLOCK_FRAMES: AtomicU32 = AtomicU32::new(0);
/// The nanoseconds from mixing a frame until it is heard; negative while the stream cannot say.
static DELAY_NANOS: AtomicI64 = AtomicI64::new(-1);

thread_local! {
    static RENDER_POSITION: Cell<Option<(usize, i64)>> = const { Cell::new(None) };
}

pub(super) fn render_position() -> Option<(usize, i64)> {
    RENDER_POSITION.get()
}

pub(super) fn watch_presentation() {
    if !OBSERVE_PRESENTATION.swap(true, Ordering::AcqRel) {
        wake_owner();
    }
}

pub(super) fn presented(generation: usize, frame: i64) -> bool {
    if CURRENT.load(Ordering::Acquire) != generation {
        // This stream closed. The game's completion must still be released.
        return true;
    }
    let reached = PRESENTED.load(Ordering::Acquire) >= frame;
    if !reached {
        watch_presentation();
    }
    reached
}

/// What the open stream really does; nothing is known while none is open.
pub(super) fn timing() -> Timing {
    if CURRENT.load(Ordering::Acquire) == 0 {
        return Timing::default();
    }
    let rate = f64::from(OUT_RATE.load(Ordering::Relaxed));
    let frames = BLOCK_FRAMES.load(Ordering::Relaxed);
    let delay = DELAY_NANOS.load(Ordering::Relaxed);
    Timing {
        rate: Some(rate),
        block: (frames > 0).then(|| f64::from(frames) / rate),
        delay: (delay >= 0).then(|| delay as f64 / 1e9),
    }
}

/// Notes how long `frame`, about to be mixed, takes to be heard, from the stream's timestamp.
fn note_delay(stream: Stream, frame: i64) {
    let Some(api) = api() else { return };
    let (mut heard, mut heard_at) = (0, 0);
    if (api.timestamp)(stream, libc::CLOCK_MONOTONIC, &mut heard, &mut heard_at) != 0 {
        return;
    }
    let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `now` is a place for one time.
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) } != 0 {
        return;
    }
    let rate = i64::from(OUT_RATE.load(Ordering::Relaxed).max(1));
    let due = heard_at + (frame - heard) * 1_000_000_000 / rate;
    let delay = due - (now.tv_sec * 1_000_000_000 + now.tv_nsec);
    if delay >= 0 {
        DELAY_NANOS.store(delay, Ordering::Relaxed);
    }
}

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
    frames_per_burst: extern "C" fn(Stream) -> i32,
    timestamp: extern "C" fn(Stream, i32, *mut i64, *mut i64) -> i32,
}

pub(super) fn set_away(away: bool) {
    AWAY.store(away, Ordering::Release);
    wake_owner();
}

pub(super) fn wake_owner() {
    if let Some(owner) = OWNER.get() {
        owner.unpark();
    }
}

pub(super) fn start() -> bool {
    let Some(api) = api() else { return false };
    std::thread::Builder::new()
        .name("ios-sound-owner".into())
        .spawn(move || own_stream(api))
        .is_ok()
}

fn output_unavailable() -> bool {
    AWAY.load(Ordering::Acquire) || is_interrupted()
}

fn own_stream(api: &Api) {
    let _ = OWNER.set(std::thread::current());
    let mut generation = 0usize;
    let mut stream = 0;
    let mut retry = INITIAL_RETRY_MILLIS;
    loop {
        let away = output_unavailable();
        if stream != 0 && (away || CURRENT.load(Ordering::Acquire) != generation) {
            CURRENT.store(0, Ordering::Release);
            (api.close)(stream);
            stream = 0;
        }
        if away || stream != 0 {
            retry = INITIAL_RETRY_MILLIS;
            if stream != 0 && OBSERVE_PRESENTATION.swap(false, Ordering::AcqRel) {
                let (mut frames, mut time) = (0, 0);
                if (api.timestamp)(stream, libc::CLOCK_MONOTONIC, &mut frames, &mut time) == 0 {
                    PRESENTED.store(frames, Ordering::Release);
                }
            }
            std::thread::park();
            continue;
        }

        generation = generation.wrapping_add(1).max(1);
        stream = open(api, generation);
        if stream == 0 {
            std::thread::park_timeout(Duration::from_millis(retry));
            retry = (retry * 2).min(MAX_RETRY_MILLIS);
        }
    }
}

fn open(api: &Api, generation: usize) -> Stream {
    let mut builder = 0;
    if (api.create_builder)(&mut builder) != 0 {
        return 0;
    }
    (api.set_channels)(builder, STEREO_CHANNELS);
    (api.set_format)(builder, FORMAT_PCM_FLOAT);
    (api.set_performance)(builder, PERFORMANCE_LOW_LATENCY);
    if let Some(set_usage) = api.set_usage {
        set_usage(builder, USAGE_GAME);
    }
    (api.set_data_callback)(builder, on_data, generation);
    (api.set_error_callback)(builder, on_error, generation);
    let mut stream = 0;
    let opened = (api.open_stream)(builder, &mut stream);
    (api.delete_builder)(builder);
    if opened != 0 {
        crate::log!("sound: AAudio would not open (error {opened})");
        return 0;
    }
    if output_unavailable() {
        (api.close)(stream);
        return 0;
    }
    let rate = (api.sample_rate)(stream);
    if rate > 0 {
        OUT_RATE.store(rate as u32, Ordering::Relaxed);
    }
    BLOCK_FRAMES.store((api.frames_per_burst)(stream).max(0) as u32, Ordering::Relaxed);
    DELAY_NANOS.store(-1, Ordering::Relaxed);
    SUBMITTED.store(0, Ordering::Relaxed);
    PRESENTED.store(0, Ordering::Relaxed);
    CURRENT.store(generation, Ordering::Release);
    if (api.start)(stream) != 0 {
        CURRENT.store(0, Ordering::Release);
        (api.close)(stream);
        crate::log!("sound: AAudio would not start");
        return 0;
    }
    crate::log!("sound: playing through AAudio at {rate} Hz");
    stream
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
            frames_per_burst: std::mem::transmute(find(c"AAudioStream_getFramesPerBurst")?),
            timestamp: std::mem::transmute(find(c"AAudioStream_getTimestamp")?),
        })
    })
    .as_ref()
}

extern "C" fn on_data(stream: Stream, generation: usize, data: *mut f32, frames: i32) -> i32 {
    if !data.is_null() && frames > 0 {
        let out = unsafe { std::slice::from_raw_parts_mut(data, frames as usize * 2) };
        if CURRENT.load(Ordering::Acquire) == generation && !output_unavailable() {
            let first = SUBMITTED.fetch_add(i64::from(frames), Ordering::Relaxed);
            BLOCK_FRAMES.store(frames as u32, Ordering::Relaxed);
            if first % DELAY_LOOK_FRAMES < i64::from(frames) {
                note_delay(stream, first);
            }
            RENDER_POSITION.set(Some((generation, first)));
            mix(out, OUT_RATE.load(Ordering::Relaxed));
            RENDER_POSITION.set(None);
        }
        if CURRENT.load(Ordering::Acquire) != generation || output_unavailable() {
            out.fill(0.0);
        }
    }
    0
}

/// Hands the failure to the stream owner without closing or starting a stream here.
extern "C" fn on_error(_stream: Stream, generation: usize, _error: i32) {
    if CURRENT
        .compare_exchange(generation, 0, Ordering::AcqRel, Ordering::Relaxed)
        .is_ok()
    {
        if let Some(owner) = OWNER.get() {
            owner.unpark();
        }
    }
}
