//! `AVCaptureDevice`s for the phone's cameras, with their formats, zoom, light and focus.
//!
//! Used by `super` for registration and by `super::{session, photos}`. Uses `super::cameras` and
//! `media::core_video` for the formats' descriptions.
//!
//! The first camera on each side is the game's "wide angle" one; Android moves between lenses by itself.
//!
//! Main parts, in order: `register`, finding devices, what a device says of itself, formats, and
//! what a game sets on it.

use std::sync::OnceLock;

use super::super::{AUDIO, VIDEO};
use super::cameras::{ask_app, cameras, request, status, Camera, DENIED};
use super::microphone_device as microphone;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::media::core_video::{self, CmTime, VideoDescription};
use crate::apple::shared::object::{changing, class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const WIDE: &str = "AVCaptureDeviceTypeBuiltInWideAngleCamera";
/// Which of the phone's cameras a device object stands for.
const PLACE: &str = "cameraPlace";
const ZOOM: &str = "videoZoomFactor";
/// `AVCaptureFocusModeContinuousAutoFocus`, and the same for exposure and white balance.
const CONTINUOUS: u64 = 2;
/// `AVCaptureTorchModeOn`.
const LIGHT_ON: isize = 1;
const FEWEST_FRAMES: f64 = 1.0;
/// The largest moving picture a game gets: an iPhone's widest usual one.
const LARGEST: u32 = 1920;

pub(super) fn register() {
    let device = runtime::class_named("AVCaptureDevice");
    class_methods(
        device,
        &[
            ("devices", all as usize),
            ("devicesWithMediaType:", with_type as usize),
            ("defaultDeviceWithMediaType:", usual as usize),
            ("defaultDeviceWithDeviceType:mediaType:position:", usual_of as usize),
            ("deviceWithUniqueID:", by_name as usize),
            ("systemPreferredCamera", system_choice as usize),
            ("userPreferredCamera", system_choice as usize),
            ("authorizationStatusForMediaType:", authorization as usize),
            ("requestAccessForMediaType:completionHandler:", ask as usize),
        ],
    );
    class_methods(
        runtime::class_named("AVCaptureDeviceDiscoverySession"),
        &[(
            "discoverySessionWithDeviceTypes:mediaType:position:",
            discovered as usize,
        )],
    );
    register_facts(device);
    register_settings(device);
}

fn register_facts(device: Class) {
    methods(
        device,
        &[
            ("uniqueID", unique_name as usize),
            ("modelID", unique_name as usize),
            ("localizedName", shown_name as usize),
            ("manufacturer", maker as usize),
            ("deviceType", kind as usize),
            ("position", position as usize),
            ("hasMediaType:", has_type as usize),
            ("supportsAVCaptureSessionPreset:", takes_preset as usize),
            ("isConnected", yes as usize),
            ("isSuspended", no as usize),
            ("isInUseByAnotherApplication", no as usize),
            ("hasTorch", has_light as usize),
            ("isTorchAvailable", has_light as usize),
            ("isTorchModeSupported:", takes_light as usize),
            ("hasFlash", has_light as usize),
            ("isFlashAvailable", has_light as usize),
            ("isFlashModeSupported:", takes_light as usize),
            ("isFocusModeSupported:", takes_mode as usize),
            ("isExposureModeSupported:", takes_mode as usize),
            ("isWhiteBalanceModeSupported:", takes_mode as usize),
            ("isFocusPointOfInterestSupported", yes as usize),
            ("isExposurePointOfInterestSupported", yes as usize),
            ("isAdjustingFocus", no as usize),
            ("isAdjustingExposure", no as usize),
            ("isAdjustingWhiteBalance", no as usize),
            ("minAvailableVideoZoomFactor", least_zoom as usize),
            ("maxAvailableVideoZoomFactor", most_zoom as usize),
            ("formats", formats as usize),
            ("lockForConfiguration:", lock as usize),
            ("unlockForConfiguration", unlock as usize),
        ],
    );
}

fn register_settings(device: Class) {
    methods(
        device,
        &[
            ("activeFormat", active_format as usize),
            ("setActiveFormat:", set_active_format as usize),
            ("videoZoomFactor", zoom as usize),
            ("setVideoZoomFactor:", set_zoom as usize),
            ("rampToVideoZoomFactor:withRate:", ramp_zoom as usize),
            ("cancelVideoZoomRamp", nothing as usize),
            ("isRampingVideoZoom", no as usize),
            ("torchMode", torch as usize),
            ("setTorchMode:", set_torch as usize),
            ("setTorchModeOnWithLevel:error:", set_torch_level as usize),
            ("isTorchActive", torch_burns as usize),
            ("torchLevel", torch_level as usize),
            ("flashMode", flash as usize),
            ("setFlashMode:", set_flash as usize),
            ("focusMode", focus as usize),
            ("setFocusMode:", set_focus as usize),
            ("exposureMode", exposure as usize),
            ("setExposureMode:", set_exposure as usize),
            ("whiteBalanceMode", balance as usize),
            ("setWhiteBalanceMode:", set_balance as usize),
            ("focusPointOfInterest", focus_point as usize),
            ("setFocusPointOfInterest:", set_focus_point as usize),
            ("exposurePointOfInterest", focus_point as usize),
            ("setExposurePointOfInterest:", set_focus_point as usize),
        ],
    );
}

// ----- Finding devices -----

/// The device objects a game sees: the first camera on the back, then the first on the front.
fn devices() -> &'static [Id] {
    static DEVICES: OnceLock<Vec<Id>> = OnceLock::new();
    DEVICES.get_or_init(|| {
        let first = |front: bool| cameras().iter().position(|camera| camera.front == front);
        let make = |place: usize| {
            let device = runtime::alloc_instance(runtime::class_named("AVCaptureDevice"));
            property_set(device, PLACE, place as u64);
            device
        };
        [first(false), first(true)].into_iter().flatten().map(make).collect()
    })
}

/// The camera behind a device object.
pub(super) fn camera_of(device: Id) -> Option<&'static Camera> {
    match property_get(device, PLACE) {
        Some(place) if devices().contains(&device) => cameras().get(place as usize),
        _ => None,
    }
}

fn is_video(media: Id) -> bool {
    media != 0 && string::get(media) == VIDEO
}

fn list(devices: &[Id]) -> Id {
    collections::array_autoreleased(devices)
}

fn is_audio(media: Id) -> bool {
    media != 0 && string::get(media) == AUDIO
}

/// The cameras, then the microphone.
fn everything() -> Vec<Id> {
    devices().iter().copied().chain(microphone::device()).collect()
}

fn of_media(media: Id) -> Vec<Id> {
    if is_video(media) {
        devices().to_vec()
    } else if is_audio(media) {
        microphone::device().into_iter().collect()
    } else {
        Vec::new()
    }
}

extern "C" fn all(_: Class, _: Sel) -> Id {
    list(&everything())
}

extern "C" fn with_type(_: Class, _: Sel, media: Id) -> Id {
    list(&of_media(media))
}

extern "C" fn usual(_: Class, _: Sel, media: Id) -> Id {
    of_media(media).first().copied().unwrap_or(0)
}

extern "C" fn system_choice(class: Class, selector: Sel) -> Id {
    usual(class, selector, string::hand_out(VIDEO))
}

/// The devices of a kind (nothing: any) on a side (0: both).
fn matching(kinds: &[String], media: Id, side: isize) -> Vec<Id> {
    let asked = |wanted: &str| kinds.is_empty() || kinds.iter().any(|kind| kind == wanted);
    let fits = |device: &Id| side == 0 || position(*device, 0) == side;
    let mut found: Vec<Id> = Vec::new();
    if asked(WIDE) && (media == 0 || is_video(media)) {
        found.extend(devices().iter().copied().filter(fits));
    }
    if asked(microphone::KIND) && (media == 0 || is_audio(media)) {
        found.extend(microphone::device().filter(fits));
    }
    found
}

extern "C" fn usual_of(_: Class, _: Sel, kind: Id, media: Id, side: isize) -> Id {
    let found = matching(&[string::get(kind)], media, side);
    found.first().copied().unwrap_or(0)
}

extern "C" fn discovered(class: Class, _: Sel, kinds: Id, media: Id, side: isize) -> Id {
    let kinds: Vec<String> = collections::array_items(kinds).into_iter().map(string::get).collect();
    let session = runtime::alloc_instance(class);
    property_set_object(session, "devices", list(&matching(&kinds, media, side)));
    let none = runtime::send(runtime::class_named("NSSet"), "set", &[]);
    property_set_object(session, "supportedMultiCamDeviceSets", none);
    counted::autorelease(session)
}

extern "C" fn by_name(_: Class, _: Sel, name: Id) -> Id {
    let name = string::get(name);
    let known = |device: &Id| string::get(unique_name(*device, 0)) == name;
    everything().into_iter().find(known).unwrap_or(0)
}

extern "C" fn authorization(_: Class, _: Sel, media: Id) -> isize {
    if is_video(media) {
        status()
    } else if is_audio(media) {
        microphone::status()
    } else {
        DENIED
    }
}

extern "C" fn ask(_: Class, _: Sel, media: Id, handler: usize) {
    if is_video(media) {
        request(handler);
    } else if is_audio(media) {
        microphone::request(handler);
    } else {
        done_blocks::tell(handler, &[]);
    }
}

// ----- What a device says of itself -----

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn nothing(_: Id, _: Sel) {}

fn is_front(device: Id) -> bool {
    camera_of(device).is_some_and(|camera| camera.front)
}

extern "C" fn unique_name(this: Id, _: Sel) -> Id {
    if microphone::is_it(this) {
        return string::hand_out(microphone::UNIQUE);
    }
    let number = u8::from(is_front(this));
    string::hand_out(&format!(
        "com.apple.avfoundation.avcapturedevice.built-in_video:{number}"
    ))
}

extern "C" fn shown_name(this: Id, _: Sel) -> Id {
    if microphone::is_it(this) {
        return string::hand_out(microphone::NAME);
    }
    string::hand_out(if is_front(this) { "Front Camera" } else { "Back Camera" })
}

extern "C" fn maker(_: Id, _: Sel) -> Id {
    string::hand_out("Apple Inc.")
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    string::hand_out(if microphone::is_it(this) {
        microphone::KIND
    } else {
        WIDE
    })
}

/// `AVCaptureDevicePosition`: 1 for the back, 2 for the front, 0 where there are no sides.
extern "C" fn position(this: Id, _: Sel) -> isize {
    if microphone::is_it(this) {
        return 0;
    }
    1 + isize::from(is_front(this))
}

extern "C" fn has_type(this: Id, _: Sel, media: Id) -> bool {
    if microphone::is_it(this) {
        is_audio(media)
    } else {
        is_video(media)
    }
}

extern "C" fn has_light(this: Id, _: Sel) -> bool {
    camera_of(this).is_some_and(|camera| camera.has_light)
}

extern "C" fn takes_light(this: Id, selector: Sel, mode: isize) -> bool {
    mode == 0 || has_light(this, selector)
}

/// Locked, automatic and continuous focus, exposure and white balance; Android keeps to the last.
extern "C" fn takes_mode(_: Id, _: Sel, mode: isize) -> bool {
    (0..=CONTINUOUS as isize).contains(&mode)
}

extern "C" fn least_zoom(_: Id, _: Sel) -> f64 {
    1.0
}

extern "C" fn most_zoom(this: Id, _: Sel) -> f64 {
    camera_of(this).map_or(1.0, |camera| camera.most_zoom.max(1.0))
}

extern "C" fn lock(_: Id, _: Sel, error: *mut Id) -> bool {
    if !error.is_null() {
        // SAFETY: the game passes room for one object.
        unsafe { *error = 0 };
    }
    true
}

/// A running camera takes over what the game set, such as its speed.
extern "C" fn unlock(this: Id, _: Sel) {
    super::session::device_changed(this);
}

// ----- Formats -----

/// The size of moving pictures a preset stands for; `None` for one no camera here has.
pub(super) fn size_for(camera: &Camera, preset: &str) -> Option<(u32, u32)> {
    let within = |size: &&(u32, u32)| size.0 <= LARGEST;
    let shaped = |size: &&(u32, u32), wide: u32, high: u32| size.0 * high == size.1 * wide;
    let largest = |wide: u32, high: u32| {
        let mut fitting = camera.sizes.iter().filter(within);
        fitting.find(|size| shaped(size, wide, high)).copied()
    };
    // The nearest size at least as large, of the same shape if there is one.
    let nearest = |wide: u32, high: u32| {
        let covers = |size: &&(u32, u32)| size.0 >= wide && size.1 >= high;
        let mut covering = camera.sizes.iter().rev().filter(covers);
        let same = covering.clone().find(|size| shaped(size, wide, high));
        same.or_else(|| covering.next()).copied()
    };
    let any = || camera.sizes.iter().find(within).or(camera.sizes.last()).copied();
    match preset.trim_start_matches("AVCaptureSessionPreset") {
        "Photo" => largest(4, 3).or_else(any),
        "High" | "InputPriority" | "" => largest(16, 9).or_else(any),
        "Medium" => nearest(480, 360).or_else(any),
        "Low" => nearest(192, 144).or_else(any),
        "iFrame960x540" => nearest(960, 540),
        "iFrame1280x720" => nearest(1280, 720),
        exact => {
            let (wide, high) = exact.split_once('x')?;
            let size = (wide.parse().ok()?, high.parse().ok()?);
            // The two small ones are taken from the nearest there is; an iPhone has them all.
            camera
                .sizes
                .contains(&size)
                .then_some(size)
                .or_else(|| (size.0 <= 640).then(|| nearest(size.0, size.1)).flatten())
        }
    }
}

extern "C" fn takes_preset(this: Id, _: Sel, preset: Id) -> bool {
    camera_of(this).is_some_and(|camera| size_for(camera, &string::get(preset)).is_some())
}

fn make_format(camera: &Camera, (width, height): (u32, u32)) -> Id {
    let format = runtime::alloc_instance(runtime::class_named("AVCaptureDeviceFormat"));
    let description =
        core_video::make_video_description_part(VideoDescription::unpacked(core_video::FORMAT_420V, width, height), 0);
    let range = runtime::alloc_instance(runtime::class_named("AVFrameRateRange"));
    property_set(range, "minFrameRate", FEWEST_FRAMES.to_bits());
    property_set(range, "maxFrameRate", f64::from(camera.most_frames.max(1)).to_bits());
    property_set_object(format, "mediaType", string::hand_out(VIDEO));
    property_set_object(format, "formatDescription", description);
    property_set_object(format, "videoSupportedFrameRateRanges", list(&[range]));
    property_set(format, "videoFieldOfView", u64::from(camera.field_of_view.to_bits()));
    property_set(format, "videoMaxZoomFactor", camera.most_zoom.to_bits());
    property_set(format, "formatWidth", u64::from(width));
    property_set(format, "formatHeight", u64::from(height));
    for made in [description, range] {
        counted::release(made);
    }
    format
}

/// Smallest first, as an iPhone lists them.
extern "C" fn formats(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "formats").filter(|&known| known != 0) {
        return known as Id;
    }
    let Some(camera) = camera_of(this) else {
        return list(&[]);
    };
    let made: Vec<Id> = camera
        .sizes
        .iter()
        .rev()
        .map(|&size| make_format(camera, size))
        .collect();
    let formats = list(&made);
    property_set_object(this, "formats", formats);
    made.into_iter().for_each(counted::release);
    formats
}

fn size_of(format: Id) -> (u32, u32) {
    let side = |key| property_get(format, key).unwrap_or(0) as u32;
    (side("formatWidth"), side("formatHeight"))
}

/// The size a game chose by a format of the device, which then goes before the session's preset.
pub(super) fn chosen_size(device: Id) -> Option<(u32, u32)> {
    let format = property_get(device, "activeFormat").filter(|&format| format != 0)?;
    Some(size_of(format as Id))
}

extern "C" fn active_format(this: Id, _: Sel) -> Id {
    if let Some(chosen) = property_get(this, "activeFormat").filter(|&chosen| chosen != 0) {
        return chosen as Id;
    }
    let size = camera_of(this).and_then(|camera| size_for(camera, "High"));
    collections::array_items(formats(this, 0))
        .into_iter()
        .find(|&format| Some(size_of(format)) == size)
        .unwrap_or(0)
}

extern "C" fn set_active_format(this: Id, _: Sel, format: Id) {
    changing(this, "activeFormat", || {
        property_set_object(this, "activeFormat", format)
    });
    super::session::device_changed(this);
}

/// How many frames a second the game asked for, by its shortest frame.
pub(super) fn frames_for(device: Id) -> i32 {
    let most = camera_of(device).map_or(30, |camera| camera.most_frames);
    // SAFETY: the setter keeps a `CMTime` of its own under this name.
    let shortest = property_get(device, "frameDuration").map(|kept| unsafe { *(kept as *const CmTime) });
    match shortest {
        Some(time) if time.value > 0 && time.timescale > 0 => {
            let frames = (f64::from(time.timescale) / time.value as f64).round() as i32;
            frames.clamp(1, most.max(1))
        }
        _ => most.clamp(1, 30),
    }
}

// ----- What a game sets -----

extern "C" fn zoom(this: Id, _: Sel) -> f64 {
    property_get(this, ZOOM).map_or(1.0, f64::from_bits)
}

extern "C" fn set_zoom(this: Id, _: Sel, factor: f64) {
    let factor = factor.clamp(1.0, most_zoom(this, 0));
    changing(this, ZOOM, || property_set(this, ZOOM, factor.to_bits()));
    ask_app("zoom", &[&factor.to_string()]);
}

extern "C" fn ramp_zoom(this: Id, selector: Sel, factor: f64, _rate: f32) {
    set_zoom(this, selector, factor);
}

fn mode(device: Id, key: &'static str, usual: u64) -> isize {
    property_get(device, key).unwrap_or(usual) as isize
}

fn set_mode(device: Id, key: &'static str, value: isize) {
    changing(device, key, || property_set(device, key, value as u64));
}

extern "C" fn torch(this: Id, _: Sel) -> isize {
    mode(this, "torchMode", 0)
}

extern "C" fn set_torch(this: Id, _: Sel, value: isize) {
    set_mode(this, "torchMode", value);
    ask_app("light", &[if value == LIGHT_ON { "1" } else { "0" }]);
}

extern "C" fn set_torch_level(this: Id, selector: Sel, level: f32, error: *mut Id) -> bool {
    set_torch(this, selector, isize::from(level > 0.0));
    lock(this, selector, error)
}

extern "C" fn torch_burns(this: Id, selector: Sel) -> bool {
    torch(this, selector) == LIGHT_ON
}

extern "C" fn torch_level(this: Id, selector: Sel) -> f32 {
    if torch_burns(this, selector) {
        1.0
    } else {
        0.0
    }
}

extern "C" fn flash(this: Id, _: Sel) -> isize {
    mode(this, "flashMode", 0)
}

extern "C" fn set_flash(this: Id, _: Sel, value: isize) {
    set_mode(this, "flashMode", value);
}

extern "C" fn focus(this: Id, _: Sel) -> isize {
    mode(this, "focusMode", CONTINUOUS)
}

extern "C" fn set_focus(this: Id, _: Sel, value: isize) {
    set_mode(this, "focusMode", value);
    if value != 0 {
        let point = focus_point(this, 0);
        ask_app("focus", &[&point.x.to_string(), &point.y.to_string()]);
    }
}

extern "C" fn exposure(this: Id, _: Sel) -> isize {
    mode(this, "exposureMode", CONTINUOUS)
}

extern "C" fn set_exposure(this: Id, _: Sel, value: isize) {
    set_mode(this, "exposureMode", value);
}

extern "C" fn balance(this: Id, _: Sel) -> isize {
    mode(this, "whiteBalanceMode", CONTINUOUS)
}

extern "C" fn set_balance(this: Id, _: Sel, value: isize) {
    set_mode(this, "whiteBalanceMode", value);
}

/// A point of the camera's own picture, 0 to 1 each way; the middle unless the game chose one.
extern "C" fn focus_point(this: Id, _: Sel) -> Point {
    let part = |key| property_get(this, key).map_or(0.5, f64::from_bits);
    Point {
        x: part("focusX"),
        y: part("focusY"),
    }
}

extern "C" fn set_focus_point(this: Id, _: Sel, point: Point) {
    property_set(this, "focusX", point.x.to_bits());
    property_set(this, "focusY", point.y.to_bits());
}
