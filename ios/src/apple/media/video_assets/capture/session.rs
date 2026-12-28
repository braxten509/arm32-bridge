//! `AVCaptureSession` with a camera: inputs, outputs, their connections, and running.
//!
//! Used by `super` for registration, by `super::frames` and `super::photos` for what is connected, and by
//! `super::devices` when a running camera's format changes. Uses `super::cameras` for the app's side and
//! `super::preview` for the live picture.
//!
//! Main parts, in order: `register`, inputs, connections, the session's lists, running, and news of the
//! app.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::super::{AUDIO, ERROR_DOMAIN, ERROR_NOT_AUTHORIZED, VIDEO};
use super::cameras::{ask_app, request, status, ALLOWED, DENIED, NOT_ASKED};
use super::devices::{camera_of, chosen_size, frames_for, size_for};
use super::sound_output::{is_sound_connection, sound_connection_of};
use super::{microphone_device, movie_output, preview, sound_output};
use crate::apple::core_data::foundation::notifications;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{changing, class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NUMBER: &str = "captureNumber";
const RUNNING: &str = "running";
/// What ends with a session.
const END: &str = "captureEnd";
/// The class of what a session keeps to notice its own end.
const ENDING: &str = "GameBridgeCaptureEnd";
const INPUTS: &str = "inputs";
const OUTPUTS: &str = "outputs";
pub(super) const CONNECTION: &str = "connection";
/// An output's connection to the microphone, and the mark that connection carries.
pub(super) const SOUND_CONNECTION: &str = "soundConnection";
pub(super) const OF_SOUND: &str = "connectionSound";

/// The session the camera runs for: its number, and the session as a weak reference.
struct Now {
    number: u64,
    session: Box<Id>,
}

static NOW: Mutex<Option<Now>> = Mutex::new(None);

fn now() -> MutexGuard<'static, Option<Now>> {
    NOW.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let input = runtime::class_named("AVCaptureDeviceInput");
    class_methods(input, &[("deviceInputWithDevice:error:", make_input as usize)]);
    methods(
        input,
        &[
            ("initWithDevice:error:", input_init as usize),
            ("device", input_device as usize),
            ("ports", input_ports as usize),
        ],
    );
    let port = define_class("AVCaptureInputPort", "NSObject", 8);
    methods(port, &[("mediaType", port_type as usize), ("isEnabled", yes as usize)]);
    methods(
        runtime::class_named("AVCaptureSession"),
        &[
            ("setSessionPreset:", set_preset as usize),
            ("canSetSessionPreset:", takes_preset as usize),
            ("inputs", inputs as usize),
            ("outputs", outputs as usize),
            ("connections", connections as usize),
            ("canAddInput:", takes_input as usize),
            ("addInput:", add_input as usize),
            ("addInputWithNoConnections:", add_input as usize),
            ("removeInput:", remove_input as usize),
            ("canAddOutput:", takes_output as usize),
            ("addOutput:", add_output as usize),
            ("addOutputWithNoConnections:", add_output as usize),
            ("removeOutput:", remove_output as usize),
            ("beginConfiguration", begin_changes as usize),
            ("commitConfiguration", commit_changes as usize),
            ("startRunning", start as usize),
            ("stopRunning", stop as usize),
            ("isRunning", is_running as usize),
        ],
    );
    methods(
        runtime::class_named("AVCaptureOutput"),
        &[
            ("connections", output_connections as usize),
            ("connectionWithMediaType:", output_connection as usize),
        ],
    );
    methods(
        runtime::class_named("AVCaptureVideoDataOutput"),
        &[
            ("connections", output_connections as usize),
            ("connectionWithMediaType:", output_connection as usize),
        ],
    );
    register_connection();
    sweeper::sweep_releasing_class(define_class(ENDING, "NSObject", 8), session_ended);
}

fn register_connection() {
    let connection = define_class("AVCaptureConnection", "NSObject", 8);
    methods(
        connection,
        &[
            ("isEnabled", is_enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("isActive", yes as usize),
            ("output", connection_output as usize),
            ("videoPreviewLayer", connection_layer as usize),
            ("inputPorts", connection_ports as usize),
            ("isVideoOrientationSupported", takes_turning as usize),
            ("videoOrientation", orientation as usize),
            ("setVideoOrientation:", set_orientation as usize),
            ("isVideoRotationAngleSupported:", takes_angle as usize),
            ("videoRotationAngle", rotation_angle as usize),
            ("setVideoRotationAngle:", set_rotation_angle as usize),
            ("isVideoMirroringSupported", takes_turning as usize),
            ("audioChannels", sound_output::audio_channels as usize),
            ("isVideoMirrored", is_mirrored as usize),
            ("setVideoMirrored:", set_mirrored as usize),
            ("automaticallyAdjustsVideoMirroring", mirrors_itself as usize),
            ("setAutomaticallyAdjustsVideoMirroring:", set_mirrors_itself as usize),
            ("isVideoStabilizationSupported", no as usize),
            ("preferredVideoStabilizationMode", no_mode as usize),
            ("setPreferredVideoStabilizationMode:", ignore_mode as usize),
            ("activeVideoStabilizationMode", no_mode as usize),
        ],
    );
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn no_mode(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn ignore_mode(_: Id, _: Sel, _: isize) {}

fn object(holder: Id, key: &'static str) -> Id {
    property_get(holder, key).unwrap_or(0) as Id
}

fn items(holder: Id, key: &'static str) -> Vec<Id> {
    match object(holder, key) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

// ----- Inputs -----

extern "C" fn make_input(class: Class, _: Sel, device: Id, error: *mut Id) -> Id {
    let input = runtime::alloc_instance(class);
    counted::autorelease(input_init(input, 0, device, error))
}

extern "C" fn input_init(this: Id, _: Sel, device: Id, error: *mut Id) -> Id {
    let mut problem = 0;
    let sound = microphone_device::is_it(device);
    let allowed = match sound {
        true => microphone_device::status(),
        false => status(),
    };
    if (!sound && camera_of(device).is_none()) || allowed == DENIED {
        let text = match sound {
            true => "Cannot use iPhone Microphone",
            false => "Cannot use Back Camera",
        };
        problem = extras::error_autoreleased(ERROR_DOMAIN, ERROR_NOT_AUTHORIZED, text);
    } else if allowed == NOT_ASKED {
        // An iPhone asks the player by itself now.
        match sound {
            true => microphone_device::request(0),
            false => request(0),
        }
    }
    if !error.is_null() {
        // SAFETY: the game passes room for one object.
        unsafe { *error = problem };
    }
    if problem != 0 {
        return 0;
    }
    property_set_object(this, "device", device);
    this
}

extern "C" fn input_device(this: Id, _: Sel) -> Id {
    object(this, "device")
}

extern "C" fn input_ports(this: Id, _: Sel) -> Id {
    if object(this, "ports") == 0 {
        let port = runtime::alloc_instance(runtime::class_named("AVCaptureInputPort"));
        property_set(port, "portInput", this as u64);
        property_set_object(this, "ports", collections::array_autoreleased(&[port]));
        counted::release(port);
    }
    object(this, "ports")
}

extern "C" fn port_type(this: Id, _: Sel) -> Id {
    let sound = is_sound_input(object(this, "portInput"));
    string::hand_out(if sound { AUDIO } else { VIDEO })
}

fn is_sound_input(input: Id) -> bool {
    input != 0 && microphone_device::is_it(object(input, "device"))
}

/// The session's input of one of the two kinds.
fn input_of(session: Id, sound: bool) -> Option<Id> {
    items(session, INPUTS)
        .into_iter()
        .find(|&input| is_sound_input(input) == sound)
}

pub(super) fn sound_input_of(session: Id) -> Option<Id> {
    input_of(session, true)
}

// ----- Connections -----

/// The connection of pictures of an output or preview layer, once its session has a camera.
pub(super) fn connection_of(end: Id) -> Id {
    let session = object(end, "session");
    if session == 0 || input_of(session, false).is_none() || sound_output::is_sound_output(end) {
        return 0;
    }
    kept_connection(end, CONNECTION, false)
}

pub(super) fn kept_connection(end: Id, key: &'static str, sound: bool) -> Id {
    let known = object(end, key);
    if known != 0 {
        return known;
    }
    let made = runtime::alloc_instance(runtime::class_named("AVCaptureConnection"));
    property_set(made, "connectionEnd", end as u64);
    property_set(made, OF_SOUND, u64::from(sound));
    property_set_object(end, key, made);
    counted::release(made);
    made
}

extern "C" fn takes_turning(this: Id, _: Sel) -> bool {
    !is_sound_connection(this)
}

extern "C" fn output_connection(this: Id, _: Sel, media: Id) -> Id {
    match media {
        0 => 0,
        media if string::get(media) == VIDEO => connection_of(this),
        media if string::get(media) == AUDIO => sound_connection_of(this),
        _ => 0,
    }
}

fn connections_at(end: Id) -> impl Iterator<Item = Id> {
    [connection_of(end), sound_connection_of(end)]
        .into_iter()
        .filter(|&connection| connection != 0)
}

extern "C" fn output_connections(this: Id, _: Sel) -> Id {
    let all: Vec<Id> = connections_at(this).collect();
    collections::array_autoreleased(&all)
}

fn end_of(connection: Id) -> Id {
    object(connection, "connectionEnd")
}

fn is_layer(end: Id) -> bool {
    runtime::is_kind_of(end, runtime::class_named("CALayer"))
}

extern "C" fn connection_output(this: Id, _: Sel) -> Id {
    Some(end_of(this))
        .filter(|&end| end != 0 && !is_layer(end))
        .unwrap_or(0)
}

extern "C" fn connection_layer(this: Id, _: Sel) -> Id {
    Some(end_of(this)).filter(|&end| end != 0 && is_layer(end)).unwrap_or(0)
}

extern "C" fn connection_ports(this: Id, _: Sel) -> Id {
    match input_of(object(end_of(this), "session"), is_sound_connection(this)) {
        Some(input) => input_ports(input, 0),
        None => collections::array_autoreleased(&[]),
    }
}

/// Shows a change of a connection where it leads to a preview layer.
fn show_end(connection: Id) {
    let end = end_of(connection);
    if end != 0 && is_layer(end) {
        preview::show(end);
    }
}

/// How far a picture is turned, clockwise; a preview stands upright by itself, and pictures for a game
/// lie as the camera sees them.
pub(super) fn angle(connection: Id) -> i32 {
    let usual = if is_layer(end_of(connection)) { 90 } else { 0 };
    property_get(connection, "videoRotationAngle").map_or(usual, |chosen| chosen as i32)
}

fn set_angle(connection: Id, angle: i32) {
    property_set(connection, "videoRotationAngle", angle as u64);
    show_end(connection);
}

/// The angles of the four `AVCaptureVideoOrientation`s: the front camera lies the other way round.
fn angles(connection: Id) -> [i32; 4] {
    let front = device_of(object(end_of(connection), "session")).is_some_and(is_front);
    if front {
        [90, 270, 180, 0]
    } else {
        [90, 270, 0, 180]
    }
}

extern "C" fn orientation(this: Id, _: Sel) -> isize {
    let angle = angle(this);
    let place = angles(this).iter().position(|&known| known == angle);
    1 + place.unwrap_or(0) as isize
}

extern "C" fn set_orientation(this: Id, _: Sel, value: isize) {
    if (1..=4).contains(&value) {
        set_angle(this, angles(this)[value as usize - 1]);
    }
}

extern "C" fn takes_angle(_: Id, _: Sel, angle: f64) -> bool {
    [0.0, 90.0, 180.0, 270.0].contains(&angle)
}

extern "C" fn rotation_angle(this: Id, _: Sel) -> f64 {
    f64::from(angle(this))
}

extern "C" fn set_rotation_angle(this: Id, selector: Sel, angle: f64) {
    if takes_angle(this, selector, angle) {
        set_angle(this, angle as i32);
    }
}

fn flag(holder: Id, key: &'static str, usual: bool) -> bool {
    property_get(holder, key).map_or(usual, |value| value != 0)
}

pub(super) extern "C" fn is_enabled(this: Id, _: Sel) -> bool {
    flag(this, "enabled", true)
}

extern "C" fn set_enabled(this: Id, _: Sel, on: bool) {
    property_set(this, "enabled", u64::from(on));
    show_end(this);
}

extern "C" fn mirrors_itself(this: Id, _: Sel) -> bool {
    flag(this, "mirrorsItself", true)
}

extern "C" fn set_mirrors_itself(this: Id, _: Sel, on: bool) {
    property_set(this, "mirrorsItself", u64::from(on));
    show_end(this);
}

/// By itself only the live picture of the front camera is mirrored.
pub(super) extern "C" fn is_mirrored(this: Id, selector: Sel) -> bool {
    if mirrors_itself(this, selector) {
        let end = end_of(this);
        is_layer(end) && device_of(object(end, "session")).is_some_and(is_front)
    } else {
        flag(this, "mirrored", false)
    }
}

extern "C" fn set_mirrored(this: Id, _: Sel, on: bool) {
    property_set(this, "mirrored", u64::from(on));
    property_set(this, "mirrorsItself", 0);
    show_end(this);
}

fn is_front(device: Id) -> bool {
    camera_of(device).is_some_and(|camera| camera.front)
}

// ----- The session's lists -----

fn keep(session: Id, key: &'static str, list: &[Id]) {
    let list = collections::array_autoreleased(list);
    property_set_object(session, key, list);
    if key == OUTPUTS {
        // Also with what ends with the session, so that no output goes on naming a session that is gone.
        number_of(session);
        property_set_object(object(session, END), OUTPUTS, list);
    }
}

/// The camera of a session.
pub(super) fn device_of(session: Id) -> Option<Id> {
    let input = input_of(session, false)?;
    Some(object(input, "device")).filter(|&device| device != 0)
}

pub(super) fn outputs_of(session: Id) -> Vec<Id> {
    items(session, OUTPUTS)
}

extern "C" fn inputs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&items(this, INPUTS))
}

extern "C" fn outputs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&items(this, OUTPUTS))
}

extern "C" fn connections(this: Id, _: Sel) -> Id {
    let all: Vec<Id> = items(this, OUTPUTS).into_iter().flat_map(connections_at).collect();
    collections::array_autoreleased(&all)
}

/// One camera and one microphone.
extern "C" fn takes_input(this: Id, _: Sel, input: Id) -> bool {
    input != 0 && object(input, "device") != 0 && input_of(this, is_sound_input(input)).is_none()
}

extern "C" fn add_input(this: Id, selector: Sel, input: Id) {
    if takes_input(this, selector, input) {
        let mut list = items(this, INPUTS);
        list.push(input);
        keep(this, INPUTS, &list);
        changed(this);
    }
}

extern "C" fn remove_input(this: Id, _: Sel, input: Id) {
    let mut list = items(this, INPUTS);
    list.retain(|&kept| kept != input);
    keep(this, INPUTS, &list);
    changed(this);
}

extern "C" fn takes_output(this: Id, _: Sel, output: Id) -> bool {
    output != 0 && !items(this, OUTPUTS).contains(&output)
}

extern "C" fn add_output(this: Id, selector: Sel, output: Id) {
    if takes_output(this, selector, output) {
        let mut list = items(this, OUTPUTS);
        list.push(output);
        keep(this, OUTPUTS, &list);
        // An output belongs to its session, which keeps it.
        property_set(output, "session", this as u64);
        changed(this);
    }
}

fn leave_session(output: Id) {
    if movie_output::is_movie_output(output) {
        movie_output::interrupted(output);
    }
    property_set(output, "session", 0);
    property_set_object(output, CONNECTION, 0);
    property_set_object(output, SOUND_CONNECTION, 0);
}

extern "C" fn remove_output(this: Id, _: Sel, output: Id) {
    let mut list = items(this, OUTPUTS);
    if list.contains(&output) {
        list.retain(|&kept| kept != output);
        leave_session(output);
        keep(this, OUTPUTS, &list);
        changed(this);
    }
}

extern "C" fn takes_preset(this: Id, _: Sel, preset: Id) -> bool {
    let camera = device_of(this).and_then(camera_of);
    camera.is_none_or(|camera| size_for(camera, &string::get(preset)).is_some())
}

extern "C" fn set_preset(this: Id, _: Sel, preset: Id) {
    property_set_object(this, "preset", preset);
    // A preset and a format of the game's own choice take each other's place.
    if let Some(device) = device_of(this).filter(|_| string::get(preset) != "AVCaptureSessionPresetInputPriority") {
        property_set_object(device, "activeFormat", 0);
    }
    changed(this);
}

extern "C" fn begin_changes(this: Id, _: Sel) {
    property_set(this, "changesOpen", property_get(this, "changesOpen").unwrap_or(0) + 1);
}

extern "C" fn commit_changes(this: Id, _: Sel) {
    let open = property_get(this, "changesOpen").unwrap_or(0).saturating_sub(1);
    property_set(this, "changesOpen", open);
    changed(this);
}

// ----- Running -----

/// The number the app knows a session by.
pub(super) fn number_of(session: Id) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    if let Some(known) = property_get(session, NUMBER) {
        return known;
    }
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    property_set(session, NUMBER, number);
    // Ends with the session, and stops the camera if that never did.
    let end = runtime::alloc_instance(runtime::class_named(ENDING));
    property_set(end, NUMBER, number);
    property_set_object(session, END, end);
    counted::release(end);
    number
}

fn session_ended(end: Id) {
    let number = property_get(end, NUMBER).unwrap_or(0);
    let gone = now().take_if(|now| now.number == number);
    if let Some(mut gone) = gone {
        counted::store_weak(&mut *gone.session, 0);
        ask_app("stop", &[&number.to_string()]);
    }
    sound_output::stop(number);
    items(end, OUTPUTS).into_iter().for_each(leave_session);
}

/// The running session of this number, held until the caller releases it.
pub(super) fn held_session(number: u64) -> Option<Id> {
    let now = now();
    let now = now.as_ref().filter(|now| now.number == number)?;
    Some(counted::load_weak_retained(&*now.session)).filter(|&session| session != 0)
}

/// The size of moving pictures a session's camera gives.
pub(super) fn size_now(session: Id, device: Id) -> Option<(u32, u32)> {
    let preset = string::get(runtime::send(session, "sessionPreset", &[]));
    chosen_size(device).or_else(|| size_for(camera_of(device)?, &preset))
}

/// Has the app run the camera as the session is set up now; it changes only what is different.
fn run_camera(session: Id) {
    if status() != ALLOWED {
        return crate::log!("AVCaptureSession: runs without pictures until the player allows the camera");
    }
    let number = number_of(session).to_string();
    let Some(device) = device_of(session) else {
        ask_app("stop", &[&number]);
        return;
    };
    let (Some(camera), Some(size)) = (camera_of(device), size_now(session, device)) else {
        return;
    };
    let wanted = outputs_of(session).into_iter().any(super::frames::takes_frames);
    let takes_photos = outputs_of(session).into_iter().any(super::photos::is_photo_output);
    let photo = if takes_photos { camera.photo } else { (0, 0) };
    let words = [
        number,
        camera.id.clone(),
        size.0.to_string(),
        size.1.to_string(),
        frames_for(device).to_string(),
        u8::from(wanted).to_string(),
        photo.0.to_string(),
        photo.1.to_string(),
    ];
    ask_app("run", &words.each_ref().map(String::as_str));
}

/// Something of a session changed: a running one goes on with it once the game has made all its changes.
fn changed(session: Id) {
    if is_running(session, 0) && property_get(session, "changesOpen").unwrap_or(0) == 0 {
        run_camera(session);
        preview::refresh(session);
        sound_output::refresh(session);
    }
}

/// The player allowed the microphone while a session had started.
pub(super) fn sound_allowed() {
    let number = now().as_ref().map(|now| now.number);
    if let Some(number) = number {
        later_with(number, sound_output::refresh);
    }
}

/// What an output takes changed.
pub(super) fn output_changed(output: Id) {
    let session = object(output, "session");
    if session != 0 {
        changed(session);
    }
}

/// A camera's format or speed changed.
pub(super) fn device_changed(device: Id) {
    let number = now().as_ref().map(|now| now.number);
    if let Some(session) = number.and_then(held_session) {
        if device_of(session) == Some(device) {
            changed(session);
        }
        counted::release(session);
    }
}

pub(super) extern "C" fn is_running(this: Id, _: Sel) -> bool {
    flag(this, RUNNING, false)
}

fn post_later(name: &'static str, session: Id, info: Id) {
    for object in [session, info].into_iter().filter(|&object| object != 0) {
        counted::retain(object);
    }
    run_loop::post(Work::Native(Box::new(move || {
        notifications::post(name, session, info);
        for object in [session, info].into_iter().filter(|&object| object != 0) {
            counted::release(object);
        }
    })));
}

extern "C" fn start(this: Id, _: Sel) {
    if is_running(this, 0) {
        return;
    }
    let number = number_of(this);
    // One camera at a time: a session that starts takes it from the one before.
    let mut entry = Now {
        number,
        session: Box::new(0),
    };
    counted::store_weak(&mut *entry.session, this);
    let before = now().replace(entry);
    if let Some(mut before) = before {
        counted::store_weak(&mut *before.session, 0);
    }
    changing(this, RUNNING, || property_set(this, RUNNING, 1));
    run_camera(this);
    preview::refresh(this);
    sound_output::refresh(this);
    post_later("AVCaptureSessionDidStartRunningNotification", this, 0);
}

extern "C" fn stop(this: Id, _: Sel) {
    if !is_running(this, 0) {
        return;
    }
    let number = number_of(this);
    let gone = now().take_if(|now| now.number == number);
    if let Some(mut gone) = gone {
        counted::store_weak(&mut *gone.session, 0);
        ask_app("stop", &[&number.to_string()]);
    }
    changing(this, RUNNING, || property_set(this, RUNNING, 0));
    preview::refresh(this);
    sound_output::stop(number);
    outputs_of(this)
        .into_iter()
        .filter(|&output| movie_output::is_movie_output(output))
        .for_each(movie_output::interrupted);
    post_later("AVCaptureSessionDidStopRunningNotification", this, 0);
}

// ----- News of the app -----

/// Runs `work` with the running session of this number, on the main thread.
fn later_with(number: u64, work: impl FnOnce(Id) + Send + 'static) {
    run_loop::post(Work::Native(Box::new(move || {
        if let Some(session) = held_session(number) {
            work(session);
            counted::release(session);
        }
    })));
}

/// The player allowed the camera after a session had started.
pub(super) fn allowed_now() {
    if let Some(number) = now().as_ref().map(|now| now.number) {
        later_with(number, run_camera);
    }
}

/// Android's camera stopped with a problem.
pub fn failed(number: u64, problem: &str) {
    /// `AVErrorDeviceWasDisconnected`.
    const LOST: isize = -11808;
    let problem = problem.to_string();
    later_with(number, move |session| {
        crate::log!("AVCaptureSession: the camera stopped: {problem}");
        let error = extras::error_autoreleased(ERROR_DOMAIN, LOST, &problem);
        let info = collections::dictionary_from(&[(string::hand_out("AVCaptureSessionErrorKey"), error)]);
        changing(session, RUNNING, || property_set(session, RUNNING, 0));
        notifications::post("AVCaptureSessionRuntimeErrorNotification", session, info);
        counted::release(info);
    });
}

/// The player left the game (`true`) or came back: Android takes the camera meanwhile.
pub fn interrupted(number: u64, away: bool) {
    /// `AVCaptureSessionInterruptionReasonVideoDeviceNotAvailableInBackground`.
    const IN_BACKGROUND: i64 = 1;
    later_with(number, move |session| {
        if !away {
            notifications::post("AVCaptureSessionInterruptionEndedNotification", session, 0);
            return;
        }
        let reason = collections::number_int(IN_BACKGROUND);
        let info = collections::dictionary_from(&[(string::hand_out("AVCaptureSessionInterruptionReasonKey"), reason)]);
        notifications::post("AVCaptureSessionWasInterruptedNotification", session, info);
        counted::release(info);
    });
}
