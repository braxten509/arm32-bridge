//! `ARSession`: runs the camera and the turning sensors, and makes a frame of each picture.
//!
//! Used by `super::register`, `camera_feed` (pictures and interruptions) and the AR views. Uses
//! `camera_feed`, `tracking`, `frame` and `session_news`.
//!
//! The permission question comes only when a session really starts. A configuration this phone can't run
//! is answered through `session:didFailWithError:`, as an iPhone without the hardware does.
//!
//! Main parts, in order: `State`, `register`, running and pausing, pictures, anchors and the world's zero,
//! and what only world tracking can do.

use std::arch::aarch64::float32x4_t;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::camera::View;
use super::camera_feed::{self, Feed};
use super::configurations;
use super::session_anchors::{self, Lists, Turn};
use super::session_news::{self, News};
use super::tracking::{self, Zero};
use super::vectors::{self, Matrix};
use super::{errors, frame, handed_out, kept_weakly, new_identifier, ray_casts};
use crate::apple::core_data::string;
use crate::apple::media::video_assets::capture;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::{counted, done_blocks, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, closure_block, BlockHeader};

/// `AVAuthorizationStatus`es.
const NOT_ASKED: usize = 0;
const ALLOWED: usize = 3;
/// `ARSessionRunOption`s.
const RESET_TRACKING: usize = 1;
const REMOVE_ANCHORS: usize = 2;
/// `ARTrackingState`s and `ARTrackingStateReason`s.
const NOT_AVAILABLE: isize = 0;
const LIMITED: isize = 1;
const NORMAL: isize = 2;
const NO_REASON: isize = 0;
const INITIALIZING: isize = 1;
/// How long the sensors settle before tracking counts as good.
const SETTLING_SECONDS: f64 = 0.5;
/// The picture's size where a configuration names none.
const USUAL_SIZE: (u32, u32) = (1920, 1440);

/// What a session does and keeps.
#[derive(Default)]
pub(super) struct State {
    pub running: bool,
    /// Counts the runs, so that news of an earlier one is dropped.
    pub generation: u64,
    alignment: isize,
    wants_light: bool,
    size: (u32, u32),
    pub feed: Option<Feed>,
    zero: Zero,
    pub anchors: Lists,
    tracking: (isize, isize),
    steady_since: Option<f64>,
    pub frame: Id,
    /// Set while the delegate still has a frame to hear of.
    pub frame_on_its_way: Arc<AtomicBool>,
    away: bool,
}

static SESSIONS: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

/// Lets `work` read or change a session's state. No messages may be sent meanwhile.
pub(super) fn with_state<Answer>(session: Id, work: impl FnOnce(&mut State) -> Answer) -> Option<Answer> {
    let mut all: MutexGuard<'_, Option<HashMap<Id, State>>> = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
    all.as_mut()?.get_mut(&session).map(work)
}

const SESSION: &[Described] = &[Described {
    name: "ARSession",
    properties: &[
        ("delegateQueue", Kind::Strong),
        ("configuration", Kind::Strong),
        ("identifier", Kind::Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(SESSION);
    let session = runtime::class_named("ARSession");
    methods(
        session,
        &[
            ("init", init as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("runWithConfiguration:", run as usize),
            ("runWithConfiguration:options:", run_with_options as usize),
            ("pause", pause as usize),
            ("currentFrame", current_frame as usize),
            ("addAnchor:", add_anchor as usize),
            ("removeAnchor:", remove_anchor as usize),
            ("setWorldOrigin:", set_world_origin as usize),
            ("raycast:", ray_casts::nothing_found as usize),
            ("trackedRaycast:updateHandler:", no_tracked_ray as usize),
            ("updateWithCollaborationData:", ignore as usize),
            ("getCurrentWorldMapWithCompletionHandler:", world_map as usize),
            (
                "createReferenceObjectWithTransform:center:extent:completionHandler:",
                reference_object as usize,
            ),
            ("captureHighResolutionFrameWithCompletion:", high_resolution as usize),
            (
                "captureHighResolutionFrameUsingPhotoSettings:completion:",
                high_resolution_with as usize,
            ),
            ("getGeoLocationForPoint:completionHandler:", geographic_place as usize),
        ],
    );
    sweeper::sweep_releasing_class(session, ended);
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    if this != 0 {
        property_set_object(this, "identifier", new_identifier());
        let mut all = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        all.get_or_insert_with(HashMap::new).insert(this, State::default());
    }
    this
}

fn ended(session: Id) {
    let gone = SESSIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|all| all.remove(&session));
    let Some(state) = gone else {
        return;
    };
    if let Some(feed) = state.feed {
        camera_feed::stop(feed);
    }
    kept_weakly::forget(session);
    if state.frame != 0 {
        counted::release(state.frame);
    }
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    kept_weakly::read(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    kept_weakly::keep(this, "delegate", delegate);
}

// ----- Running and pausing -----

extern "C" fn run(this: Id, selector: Sel, configuration: Id) {
    run_with_options(this, selector, configuration, 0);
}

extern "C" fn run_with_options(this: Id, _: Sel, configuration: Id, options: usize) {
    if configuration == 0 {
        return;
    }
    // A configuration this phone can't run is not kept, as an iPhone keeps none.
    if !configurations::can_run(configuration) {
        return session_news::fail(this, errors::UNSUPPORTED_CONFIGURATION);
    }
    let copy = runtime::send(configuration, "copy", &[]);
    property_set_object(this, "configuration", copy);
    counted::release(copy);
    let value = |name| runtime::send(configuration, name, &[]);
    let alignment = value("worldAlignment") as isize;
    let wants_light = value("isLightEstimationEnabled") & 0xFF != 0;
    let format = configurations::video_format(configuration, 0);
    let size = configurations::size_of_format(format).unwrap_or(USUAL_SIZE);
    let generation = with_state(this, |state| {
        state.running = true;
        state.generation += 1;
        state.alignment = alignment;
        state.wants_light = wants_light;
        state.size = size;
        if options & RESET_TRACKING != 0 {
            state.zero = Zero::default();
            state.tracking = (NOT_AVAILABLE, NO_REASON);
            state.steady_since = None;
        }
        let unshown = match options & REMOVE_ANCHORS {
            0 => Vec::new(),
            _ => session_anchors::remove_all(&mut state.anchors),
        };
        (state.generation, unshown)
    });
    if let Some((generation, unshown)) = generation {
        drop(unshown);
        start_when_allowed(this, generation);
    }
}

fn camera_answer() -> usize {
    let device = runtime::class_named("AVCaptureDevice");
    runtime::send(device, "authorizationStatusForMediaType:", &[string::hand_out("vide")])
}

/// Starts the camera of run `generation`, asking the player first if nobody did yet.
fn start_when_allowed(session: Id, generation: u64) {
    match camera_answer() {
        ALLOWED => start_camera(session, generation),
        NOT_ASKED => ask_for_camera(session, generation),
        _ => session_news::fail(session, errors::CAMERA_UNAUTHORIZED),
    }
}

fn ask_for_camera(session: Id, generation: u64) {
    counted::retain(session);
    let answered = move || {
        let current = with_state(session, |state| state.running && state.generation == generation);
        if current == Some(true) {
            match camera_answer() {
                ALLOWED => start_camera(session, generation),
                _ => session_news::fail(session, errors::CAMERA_UNAUTHORIZED),
            }
        }
        counted::release(session);
    };
    let block = closure_block(Box::new(answered));
    runtime::send(
        runtime::class_named("AVCaptureDevice"),
        "requestAccessForMediaType:completionHandler:",
        &[string::hand_out("vide"), block],
    );
    // The capture code keeps a copy of its own until the player has answered.
    block_release(block as *mut BlockHeader);
}

fn start_camera(session: Id, generation: u64) {
    let Some((size, before)) = with_state(session, |state| (state.size, state.feed)) else {
        return;
    };
    if let Some(feed) = before {
        // Another session's camera is taken back by starting anew.
        if feed.size == size && capture::holds_camera(feed.capture) {
            return;
        }
        with_state(session, |state| state.feed = None);
        // Before the new one starts, so that losing the camera to it goes unheard.
        camera_feed::detach(feed);
    }
    let started = camera_feed::start(session, size);
    if let Some(feed) = before {
        camera_feed::close(feed);
    }
    let Some(feed) = started else {
        return session_news::fail(session, errors::SENSOR_FAILED);
    };
    let unwanted = with_state(session, |state| {
        if state.running && state.generation == generation && state.feed.is_none() {
            state.feed = Some(feed);
            None
        } else {
            Some(feed)
        }
    });
    if let Some(Some(feed)) = unwanted {
        camera_feed::stop(feed);
    }
    // A camera started anew ends an interruption.
    interrupted(session, false);
    session_news::wake_views(session);
}

/// Stops a session's camera, keeping what it saw last.
pub(super) fn halt(session: Id) {
    let feed = with_state(session, |state| {
        state.running = false;
        state.generation += 1;
        state.steady_since = None;
        state.feed.take()
    });
    if let Some(Some(feed)) = feed {
        camera_feed::stop(feed);
    }
    session_news::wake_views(session);
}

extern "C" fn pause(this: Id, _: Sel) {
    halt(this);
}

/// Whether a session's camera runs, and the camera's session.
pub(super) fn capture_of(session: Id) -> Option<Id> {
    with_state(session, |state| {
        state.feed.filter(|_| state.running).map(|feed| feed.capture)
    })
    .flatten()
}

/// Whether tracking is as good as it gets.
pub(super) fn is_tracking(session: Id) -> bool {
    with_state(session, |state| state.running && state.tracking.0 == NORMAL) == Some(true)
}

/// Whether the session has been told to run and not to stop.
pub(super) fn is_running(session: Id) -> bool {
    with_state(session, |state| state.running) == Some(true)
}

// ----- Pictures -----

/// A picture of the camera, taken `time` seconds after the phone started.
pub(super) fn picture_came(session: Id, image: Id, time: f64) {
    let wanted = with_state(session, |state| {
        let parts = (state.generation, state.alignment, state.wants_light, state.zero);
        let running = state.running && !state.away;
        running.then(|| {
            let capture = state.feed.map(|feed| feed.capture);
            (parts, capture, Turn::begin(&state.anchors))
        })
    });
    let Some(Some(((generation, alignment, wants_light, mut zero), Some(capture), turn))) = wanted else {
        return;
    };
    let pose = tracking::pose(&mut zero, alignment, time);
    let (light, exposure) = camera_feed::light(capture, image);
    let Some((width, height)) = size_of_image(image) else {
        return;
    };
    let Some(tracking) = with_state(session, |state| {
        tracking_of(&mut state.steady_since, pose.is_some(), time)
    }) else {
        return;
    };
    let view = View {
        transform: pose.unwrap_or(vectors::IDENTITY),
        lens: camera_feed::lens_of(width, height),
        width,
        height,
        tracking: tracking.0,
        reason: tracking.1,
        exposure,
    };
    let made = frame::make(view, image, &turn.objects(), wants_light.then_some(light), time);
    // One hold for the session, one for the message on its way.
    counted::retain(made);
    let published = with_state(session, |state| {
        // Paused or run anew while the frame was being made.
        if !state.running || state.generation != generation {
            return None;
        }
        // The game may have moved the world's zero meanwhile.
        state.zero.turn = zero.turn;
        let changed = state.tracking != tracking;
        state.tracking = tracking;
        let before = std::mem::replace(&mut state.frame, made);
        Some((changed, before, turn.finish(&mut state.anchors)))
    });
    let Some(Some((changed, before, [added, moved, removed]))) = published else {
        counted::release(made);
        counted::release(made);
        return;
    };
    if before != 0 {
        counted::release(before);
    }
    if changed {
        session_news::tell(session, News::Tracking(frame::camera_of(made), generation));
    }
    if !added.is_empty() {
        session_news::tell(session, News::Added(added));
    }
    if !moved.is_empty() {
        session_news::tell(session, News::Moved(moved));
    }
    if !removed.is_empty() {
        session_news::tell(session, News::Removed(removed));
    }
    session_news::tell(session, News::Frame(made, generation));
    counted::release(made);
    session_news::wake_views(session);
}

fn size_of_image(image: Id) -> Option<(f32, f32)> {
    let buffer = crate::apple::media::core_video::pixel_buffer::buffer_of(image)?;
    let buffer = buffer.lock().unwrap_or_else(PoisonError::into_inner);
    Some((buffer.width as f32, buffer.height as f32))
}

/// Initializing until the sensors have told of the phone's turn for a moment.
fn tracking_of(steady_since: &mut Option<f64>, known: bool, time: f64) -> (isize, isize) {
    if !known {
        *steady_since = None;
        return (LIMITED, INITIALIZING);
    }
    let since = *steady_since.get_or_insert(time);
    if time - since >= SETTLING_SECONDS {
        (NORMAL, NO_REASON)
    } else {
        (LIMITED, INITIALIZING)
    }
}

/// The player left the game, which takes the camera, or came back.
pub(super) fn interrupted(session: Id, away: bool) {
    let news = with_state(session, |state| {
        let changed = state.running && state.away != away;
        state.away = away;
        state.steady_since = None;
        changed
    });
    if news == Some(true) {
        session_news::tell(session, if away { News::Interrupted } else { News::Resumed });
    }
}

extern "C" fn current_frame(this: Id, _: Sel) -> Id {
    // Retained under the lock, so that the next picture can't end it first.
    let frame = with_state(this, |state| match state.frame {
        0 => 0,
        frame => counted::retain(frame),
    });
    match frame {
        Some(frame) if frame != 0 => counted::autorelease(frame),
        _ => 0,
    }
}

// ----- Anchors and the world's zero -----

extern "C" fn add_anchor(this: Id, _: Sel, anchor: Id) {
    if anchor != 0 {
        session_anchors::add(this, anchor);
    }
}

extern "C" fn remove_anchor(this: Id, _: Sel, anchor: Id) {
    if anchor != 0 {
        session_anchors::remove(this, anchor);
    }
}

/// Moves the world's zero to `relative`, given in the world as it is now; anchors stay where they are.
extern "C" fn set_world_origin(
    this: Id,
    _: Sel,
    first: float32x4_t,
    second: float32x4_t,
    third: float32x4_t,
    fourth: float32x4_t,
) {
    let relative = vectors::matrix_in(first, second, third, fourth);
    let back: Matrix = vectors::rigid_inverse(&relative);
    with_state(this, |state| {
        state.zero.moved = vectors::multiply(&back, &state.zero.moved)
    });
    session_anchors::move_all(this, &back);
}

// ----- What only world tracking can do -----

extern "C" fn no_tracked_ray(_: Id, _: Sel, _query: Id, _handler: usize) -> Id {
    0
}

extern "C" fn ignore(_: Id, _: Sel, _: Id) {}

fn refuse(handler: usize, values: &[Id], code: isize) {
    let mut told = values.to_vec();
    told.push(handed_out(errors::error(code)));
    done_blocks::tell(handler, &told);
}

extern "C" fn world_map(_: Id, _: Sel, handler: usize) {
    refuse(handler, &[0], errors::REQUEST_FAILED);
}

#[allow(clippy::too_many_arguments)]
extern "C" fn reference_object(
    _: Id,
    _: Sel,
    _first: float32x4_t,
    _second: float32x4_t,
    _third: float32x4_t,
    _fourth: float32x4_t,
    _center: float32x4_t,
    _extent: float32x4_t,
    handler: usize,
) {
    refuse(handler, &[0], errors::REQUEST_FAILED);
}

extern "C" fn high_resolution(_: Id, _: Sel, handler: usize) {
    refuse(handler, &[0], errors::HIGH_RESOLUTION_CAPTURE_FAILED);
}

extern "C" fn high_resolution_with(_: Id, _: Sel, _settings: Id, handler: usize) {
    refuse(handler, &[0], errors::HIGH_RESOLUTION_CAPTURE_FAILED);
}

/// The block's place and height travel apart from its error, which is its only object.
extern "C" fn geographic_place(_: Id, _: Sel, _point: float32x4_t, handler: usize) {
    refuse(handler, &[], errors::REQUEST_FAILED);
}
