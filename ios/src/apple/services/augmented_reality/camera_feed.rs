//! The camera behind an AR session: an `AVCaptureSession` of the back camera whose pictures come here.
//!
//! Used by `session`. Uses `media::video_assets::capture` through its Objective-C classes, as an app would,
//! and for the camera's lens and exposure.
//!
//! The pictures are 420f, lying as the camera lies, as ARKit's `capturedImage` is.
//!
//! Main parts, in order: `Feed`, `register`, starting and stopping, what the camera sends, and what a
//! picture tells of the lens and the light.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::frame::Light;
use super::{new_object, session, session_news};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::pixel_buffer::{buffer_of, FORMAT_YUV420_FULL_RANGE};
use crate::apple::media::core_video::samples::with_sample_ref;
use crate::apple::media::video_assets::capture;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const LISTENER: &str = "GameBridgeARFeed";
/// `AVCaptureDevicePositionBack`.
const BACK: usize = 1;
/// Every how many rows and columns the picture's brightness is read.
const BRIGHTNESS_STEP: usize = 32;
/// The exposure value, at sensitivity 100, of a room whose light counts as neutral.
const NEUTRAL_EXPOSURE_VALUE: f64 = 7.0;
/// The mean brightness, 0 to 255, of a well exposed picture.
const MIDDLE_BRIGHTNESS: f64 = 110.0;
const NEUTRAL_INTENSITY: f64 = 1000.0;
const NEUTRAL_TEMPERATURE: f64 = 6500.0;
/// How strongly the light estimate follows the exposure: four stops brighter doubles it.
const STOPS_PER_DOUBLING: f64 = 4.0;
/// The lens of an iPhone, for a camera that doesn't tell.
const USUAL_FIELD_OF_VIEW: f64 = 65.0;

/// A running camera.
#[derive(Clone, Copy)]
pub(super) struct Feed {
    pub capture: Id,
    /// The size of picture asked for.
    pub size: (u32, u32),
    listener: Id,
}

/// The session each listener brings pictures to, as a weak reference whose place stays the same.
type Listeners = HashMap<Id, Box<Id>>;

static LISTENERS: Mutex<Option<Listeners>> = Mutex::new(None);

fn listeners() -> MutexGuard<'static, Option<Listeners>> {
    LISTENERS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    let listener = define_class(LISTENER, "NSObject", INSTANCE_SIZE);
    methods(
        listener,
        &[
            ("captureOutput:didOutputSampleBuffer:fromConnection:", picture as usize),
            ("gamebridgeInterrupted:", interrupted as usize),
            ("gamebridgeResumed:", resumed as usize),
            ("gamebridgeFailed:", failed as usize),
        ],
    );
    sweeper::sweep_releasing_class(listener, |_| {});
}

// ----- Starting and stopping -----

/// Starts the back camera for a session at this size of picture; `None` if it can't be had.
pub(super) fn start(session: Id, (width, height): (u32, u32)) -> Option<Feed> {
    let class = runtime::class_named;
    let device = runtime::send(
        class("AVCaptureDevice"),
        "defaultDeviceWithDeviceType:mediaType:position:",
        &[
            string::hand_out("AVCaptureDeviceTypeBuiltInWideAngleCamera"),
            string::hand_out("vide"),
            BACK,
        ],
    );
    if device == 0 {
        return None;
    }
    let mut problem: Id = 0;
    let input = runtime::send(
        class("AVCaptureDeviceInput"),
        "deviceInputWithDevice:error:",
        &[device, std::ptr::addr_of_mut!(problem) as usize],
    );
    if input == 0 {
        return None;
    }
    let listener = new_object(LISTENER);
    let mut kept = Box::new(0);
    counted::store_weak(&mut *kept, session);
    listeners().get_or_insert_with(HashMap::new).insert(listener, kept);

    let capture = new_object("AVCaptureSession");
    runtime::send(capture, "addInput:", &[input]);
    let preset = string::hand_out(&format!("AVCaptureSessionPreset{width}x{height}"));
    if runtime::send(capture, "canSetSessionPreset:", &[preset]) & 0xFF != 0 {
        runtime::send(capture, "setSessionPreset:", &[preset]);
    }
    let output = new_object("AVCaptureVideoDataOutput");
    let format = collections::number_int(i64::from(FORMAT_YUV420_FULL_RANGE));
    let settings = collections::dictionary_from(&[(string::hand_out("PixelFormatType"), format)]);
    runtime::send(output, "setVideoSettings:", &[settings]);
    counted::release(settings);
    runtime::send(output, "setSampleBufferDelegate:queue:", &[listener, 0]);
    runtime::send(capture, "addOutput:", &[output]);
    counted::release(output);
    observe(listener, capture);
    runtime::send(capture, "startRunning", &[]);
    Some(Feed {
        capture,
        size: (width, height),
        listener,
    })
}

fn observe(listener: Id, capture: Id) {
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    for (name, message) in [
        ("AVCaptureSessionWasInterruptedNotification", "gamebridgeInterrupted:"),
        ("AVCaptureSessionInterruptionEndedNotification", "gamebridgeResumed:"),
        ("AVCaptureSessionRuntimeErrorNotification", "gamebridgeFailed:"),
    ] {
        runtime::send(
            center,
            "addObserver:selector:name:object:",
            &[
                listener,
                runtime::sel(message) as usize,
                string::hand_out(name),
                capture,
            ],
        );
    }
}

/// Stops the camera and lets go of it.
pub(super) fn stop(feed: Feed) {
    detach(feed);
    close(feed);
}

/// Hears no more of a camera.
pub(super) fn detach(feed: Feed) {
    if let Some(mut kept) = listeners().as_mut().and_then(|all| all.remove(&feed.listener)) {
        counted::store_weak(&mut *kept, 0);
    }
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    runtime::send(center, "removeObserver:", &[feed.listener]);
}

/// Stops and lets go of a camera that was detached.
pub(super) fn close(feed: Feed) {
    runtime::send(feed.capture, "stopRunning", &[]);
    counted::release(feed.capture);
    counted::release(feed.listener);
}

// ----- What the camera sends -----

/// The session of a listener, held until the caller releases it.
fn session_of(listener: Id) -> Option<Id> {
    let all = listeners();
    let kept = all.as_ref()?.get(&listener)?;
    Some(counted::load_weak_retained(&**kept)).filter(|&session| session != 0)
}

extern "C" fn picture(this: Id, _: Sel, _output: Id, sample: Id, _connection: Id) {
    let Some(session) = session_of(this) else {
        return;
    };
    let taken = with_sample_ref(sample, |sample| {
        let seconds = sample.time.value as f64 / f64::from(sample.time.timescale.max(1));
        (sample.image, seconds)
    });
    if let Some((image, time)) = taken {
        session::picture_came(session, image, time);
    }
    counted::release(session);
}

fn with_session(listener: Id, work: impl FnOnce(Id)) {
    if let Some(session) = session_of(listener) {
        work(session);
        counted::release(session);
    }
}

extern "C" fn interrupted(this: Id, _: Sel, _news: Id) {
    with_session(this, |session| session::interrupted(session, true));
}

extern "C" fn resumed(this: Id, _: Sel, _news: Id) {
    with_session(this, |session| session::interrupted(session, false));
}

extern "C" fn failed(this: Id, _: Sel, _news: Id) {
    with_session(this, |session| {
        session_news::fail(session, super::errors::SENSOR_FAILED)
    });
}

// ----- The lens and the light -----

/// The focal lengths and the middle of a picture, in pixels: `fx`, `fy`, `cx`, `cy`.
pub(super) fn lens_of(width: f32, height: f32) -> [f32; 4] {
    let lens = capture::back_lens();
    let (angle, turned) = lens.map_or((USUAL_FIELD_OF_VIEW, 0), |lens| (lens.field_of_view, lens.turned));
    // The angle spans the sensor's longer side, which a picture turned a quarter has upright.
    let across = if turned % 180 == 0 { width } else { height };
    let focal = (f64::from(across) / 2.0 / (angle.to_radians() / 2.0).tan()) as f32;
    [focal, focal, width / 2.0, height / 2.0]
}

/// The mean brightness of a picture, from 0 to 255.
fn brightness(image: Id) -> Option<f64> {
    let buffer = buffer_of(image)?;
    let buffer = buffer.lock().unwrap_or_else(PoisonError::into_inner);
    let plane = buffer.plane_bytes(0)?;
    let stride = buffer.planes.first()?.stride.max(1);
    let (mut sum, mut count) = (0u64, 0u64);
    for row in plane.chunks(stride).step_by(BRIGHTNESS_STEP) {
        for &value in row.iter().take(buffer.width).step_by(BRIGHTNESS_STEP) {
            sum += u64::from(value);
            count += 1;
        }
    }
    (count > 0).then(|| sum as f64 / count as f64)
}

/// The room's light, told from how the camera had to expose this picture; neutral while that is unknown.
pub(super) fn light(capture: Id, image: Id) -> (Light, f64) {
    let mut light = Light {
        intensity: NEUTRAL_INTENSITY,
        temperature: NEUTRAL_TEMPERATURE,
    };
    let Some(exposure) = capture::exposure_of(capture) else {
        return (light, 0.0);
    };
    let aperture = if exposure.aperture > 0.0 {
        exposure.aperture
    } else {
        1.8
    };
    if exposure.seconds > 0.0 && exposure.sensitivity > 0.0 {
        let value = (aperture * aperture / exposure.seconds).log2() - (exposure.sensitivity / 100.0).log2();
        let shown = brightness(image).unwrap_or(MIDDLE_BRIGHTNESS) / MIDDLE_BRIGHTNESS;
        let stops = value - NEUTRAL_EXPOSURE_VALUE;
        light.intensity = NEUTRAL_INTENSITY * (stops / STOPS_PER_DOUBLING).exp2() * shown.clamp(0.25, 2.0);
    }
    (light, exposure.seconds)
}
