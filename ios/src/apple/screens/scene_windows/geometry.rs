//! `UIWindowSceneGeometry`, the geometry preferences, and what a program may ask of them.
//!
//! Used by `super::register`, `super::turning` and `loader::android`. Uses `super::turning`,
//! `screens::{controls, views}`, `services::extras`, `core_data::{run_loop, string}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the phone hook and what the screen shows, `register`, the geometry object,
//! requests, the orientation lock, and the preference classes.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

use super::turning;
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::screens::views::{allows_cross_shape, screen_points};
use crate::apple::services::extras;
use crate::apple::shared::asking::ask;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::Whole;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UISceneErrorCodeGeometryRequestUnsupported` and `…Denied`.
const UNSUPPORTED: isize = 100;
const DENIED: isize = 101;
/// What the phone is told besides one way (a `UIInterfaceOrientation`, 1 to 4): "stay as you are", "as the
/// game was started", "either side of a shape", and "either upright or sideways, as the phone is held".
const STAY: i32 = 0;
const AS_STARTED: i32 = -1;
const EITHER_SIDEWAYS: i32 = 5;
const EITHER_UPRIGHT: i32 = 6;
const UPRIGHT_OR_SIDEWAYS: i32 = 7;
const ALL_WAYS: i32 = 8;
const UPRIGHT_MASK: usize = (1 << 1) | (1 << 2);
const SIDEWAYS_MASK: usize = (1 << 3) | (1 << 4);
const RECT_KEYS: [&str; 4] = ["frameX", "frameY", "frameWidth", "frameHeight"];
const PHONE_PREFERENCES: &str = "UIWindowSceneGeometryPreferencesIOS";

static TURN_SCREEN: OnceLock<fn(i32)> = OnceLock::new();
/// What the phone was last told about which way to face.
static TOLD: AtomicI32 = AtomicI32::new(AS_STARTED);
/// The last of those that came of the game's own turning, given back when a held screen is let go.
static ASKED: AtomicI32 = AtomicI32::new(AS_STARTED);
static LOCKED: AtomicBool = AtomicBool::new(false);
/// The way the phone's screen is held because the game refused another way; 0 while it is free to turn.
static HELD: AtomicIsize = AtomicIsize::new(0);
/// The refused orientation that caused `HELD`; 0 when not held.
static REFUSED: AtomicIsize = AtomicIsize::new(0);
/// The phone screen's width, height and way as Android last reported them: what it really shows.
static SHOWN: Mutex<(i32, i32, isize)> = Mutex::new((0, 0, 0));
/// The side the game turned itself to and was then told the screen does not show; 0 once the screen really
/// turns, or the game turns itself somewhere it gets.
static MISSED: AtomicIsize = AtomicIsize::new(0);

/// How the platform turns its screen.
pub fn set_turn_screen(turn: fn(i32)) {
    let _ = TURN_SCREEN.set(turn);
}

/// Re-applies the active orientation request (including an active lock or hold) after Android
/// recreates the game activity. Only runs for cross-shape apps.
pub fn rebind_screen() {
    if !allows_cross_shape() {
        return;
    }
    let request = if LOCKED.load(Ordering::Relaxed) {
        STAY
    } else {
        TOLD.load(Ordering::Relaxed)
    };
    if let Some(turn) = TURN_SCREEN.get() {
        turn(request);
    }
}

fn say(request: i32) {
    TOLD.store(request, Ordering::Relaxed);
    if let Some(turn) = TURN_SCREEN.get() {
        turn(request);
    }
}

fn ask_screen(request: i32) {
    HELD.store(0, Ordering::Relaxed);
    REFUSED.store(0, Ordering::Relaxed);
    ASKED.store(request, Ordering::Relaxed);
    say(request);
}

fn both_sides(mask: usize) -> bool {
    mask & UPRIGHT_MASK != 0 && mask & SIDEWAYS_MASK != 0
}

/// What to ask of the phone when turning to `way` (stays on `way`'s side, allowing its opposite
/// when `allowed` permits both).
fn request_for(way: isize, allowed: usize) -> i32 {
    let (sides, either) = match way {
        3 | 4 => ([3, 4], EITHER_SIDEWAYS),
        _ => ([1, 2], EITHER_UPRIGHT),
    };
    if sides.iter().all(|side| allowed & (1 << side) != 0) {
        either
    } else {
        way as i32
    }
}

/// What to ask of the phone when following `allowed` freely (upright and sideways when both fit).
fn follow_request(way: isize, allowed: usize) -> i32 {
    if both_sides(allowed) {
        if allowed & (1 << 2) != 0 {
            ALL_WAYS
        } else {
            UPRIGHT_OR_SIDEWAYS
        }
    } else {
        request_for(way, allowed)
    }
}

/// Turns the phone's screen after the game turned itself to `way`.
pub(super) fn turn_screen_to(way: isize) {
    let request = request_for(way, turning::allowed());
    ask_screen(request);
    tell_if_missed(way, request);
}

fn shown() -> MutexGuard<'static, (i32, i32, isize)> {
    SHOWN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps what Android reports the phone's screen to show.
pub fn screen_shows(width: i32, height: i32, orientation: isize) {
    let mut shown = shown();
    if shown.2 != orientation {
        MISSED.store(0, Ordering::Relaxed);
    }
    *shown = (width, height, orientation);
}

/// Asked for either side of a shape, Android keeps the side the phone is held, and says nothing when that
/// side is showing already. A game that turned itself to the other one is then told the showing side, as on
/// a real turn. Not a second time for the same side with the screen unmoved, so that a game which insists
/// can't go round in circles.
fn tell_if_missed(way: isize, request: i32) {
    let showing = shown().2;
    let sideways = |side| matches!(side, 3 | 4);
    let missed = matches!(request, EITHER_SIDEWAYS | EITHER_UPRIGHT)
        && (1..=4).contains(&showing)
        && showing != way
        && sideways(showing) == sideways(way);
    let before = MISSED.swap(if missed { way } else { 0 }, Ordering::Relaxed);
    if missed && before != way {
        // Later on the game's thread: its own turn is still being told now.
        run_loop::post(run_loop::Work::Native(Box::new(|| {
            let (width, height, orientation) = *shown();
            turning::screen_resized(width, height, orientation);
        })));
    }
}

/// Syncs what Android may rotate to with what the front screen currently allows.
///
/// One-sided apps, apps naming `UIInterfaceOrientation`, and pre-iOS-6 apps keep the single-side
/// path unchanged. Cross-shape apps also re-check an active hold and follow across shapes.
fn follow_allowed(way: isize, allowed: usize) {
    if !allows_cross_shape() {
        let told = TOLD.load(Ordering::Relaxed);
        if told == AS_STARTED || HELD.load(Ordering::Relaxed) != 0 || LOCKED.load(Ordering::Relaxed) {
            return;
        }
        let request = request_for(way, allowed);
        if request != told {
            ask_screen(request);
        }
        return;
    }
    if LOCKED.load(Ordering::Relaxed) {
        return;
    }
    let mut released_hold = false;
    if HELD.load(Ordering::Relaxed) != 0 {
        let refused = REFUSED.load(Ordering::Relaxed);
        if (1..=4).contains(&refused) && allowed & (1 << refused) != 0 && turning::page_accepts(refused) {
            HELD.store(0, Ordering::Relaxed);
            REFUSED.store(0, Ordering::Relaxed);
            released_hold = true;
        } else {
            return;
        }
    }
    let told = TOLD.load(Ordering::Relaxed);
    let request = follow_request(way, allowed);
    if request != told {
        ask_screen(request);
    } else if released_hold {
        ASKED.store(request, Ordering::Relaxed);
    }
}

/// Has the phone's screen stay facing `way`, as the game refused `refused`.
pub(super) fn hold_screen(way: isize, refused: isize) {
    REFUSED.store(refused, Ordering::Relaxed);
    HELD.store(way, Ordering::Relaxed);
    say(way as i32);
}

/// The way the phone's screen is held facing, or 0 while free to turn.
pub(super) fn held_way() -> isize {
    HELD.load(Ordering::Relaxed)
}

/// Lets a screen held facing `held` turn again, and says whether it was released.
pub(super) fn release_held(held: isize) -> bool {
    let released = !LOCKED.load(Ordering::Relaxed)
        && HELD
            .compare_exchange(held, 0, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok();
    if released {
        REFUSED.store(0, Ordering::Relaxed);
        say(ASKED.load(Ordering::Relaxed));
    }
    released
}

const PREFERENCES: &[Described] = &[
    Described {
        name: "UIWindowSceneGeometryPreferences",
        ..BARE
    },
    Described {
        name: PHONE_PREFERENCES,
        parent: "UIWindowSceneGeometryPreferences",
        properties: &[("interfaceOrientations", Whole(0))],
        of_object: &[("initWithInterfaceOrientations:", Fill(&["interfaceOrientations"]))],
        ..BARE
    },
    Described {
        name: "UIWindowSceneGeometryPreferencesMac",
        parent: "UIWindowSceneGeometryPreferences",
        ..BARE
    },
    Described {
        name: "UIWindowSceneGeometryPreferencesVision",
        parent: "UIWindowSceneGeometryPreferences",
        properties: &[("resizingRestrictions", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(PREFERENCES);
    register_places();
    let geometry = define_class("UIWindowSceneGeometry", "NSObject", 8);
    methods(
        geometry,
        &[
            ("systemFrame", system_frame as usize),
            ("coordinateSpace", coordinate_space as usize),
            ("interfaceOrientation", interface_orientation as usize),
            ("isInteractivelyResizing", not_resizing as usize),
            ("isInterfaceOrientationLocked", is_locked as usize),
            ("interfaceOrientationLocked", is_locked as usize),
            ("copyWithZone:", same as usize),
        ],
    );
    methods(
        runtime::class_named("UIWindowScene"),
        &[
            ("effectiveGeometry", effective_geometry as usize),
            ("isInterfaceOrientationLocked", scene_locked as usize),
            ("requestGeometryUpdateWithPreferences:errorHandler:", request as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("prefersInterfaceOrientationLocked", not_resizing as usize),
            (
                "setNeedsUpdateOfPrefersInterfaceOrientationLocked",
                update_lock as usize,
            ),
            (
                "setNeedsUpdateOfSupportedInterfaceOrientations",
                update_supported as usize,
            ),
        ],
    );
}

// ----- The geometry -----

/// A new record of how the scene sits on the screen now.
fn made_now() -> Id {
    let geometry = runtime::send(runtime::class_named("UIWindowSceneGeometry"), "alloc", &[]);
    let geometry = runtime::send(geometry, "init", &[]);
    let (width, height, _) = screen_points();
    for (key, value) in RECT_KEYS.into_iter().zip([0.0, 0.0, width, height]) {
        property_set(geometry, key, f64::to_bits(value));
    }
    property_set(geometry, "orientation", turning::current() as u64);
    property_set(geometry, "locked", u64::from(LOCKED.load(Ordering::Relaxed)));
    geometry
}

extern "C" fn effective_geometry(this: Id, _: Sel) -> Id {
    match property_get(this, "effectiveGeometry") {
        Some(geometry) if geometry != 0 => geometry as Id,
        _ => {
            let geometry = made_now();
            property_set_object(this, "effectiveGeometry", geometry);
            runtime::send(geometry, "release", &[]);
            geometry
        }
    }
}

/// Runs `change` between the notices key-value observers of the scene's geometry get.
pub(super) fn changing(scene: Id, change: impl FnOnce()) {
    let key = string::make("effectiveGeometry");
    effective_geometry(scene, 0);
    runtime::send(scene, "willChangeValueForKey:", &[key]);
    change();
    let geometry = made_now();
    property_set_object(scene, "effectiveGeometry", geometry);
    runtime::send(geometry, "release", &[]);
    runtime::send(scene, "didChangeValueForKey:", &[key]);
}

extern "C" fn system_frame(this: Id, _: Sel) -> Rect {
    let [x, y, width, height] = RECT_KEYS.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn coordinate_space(_this: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[])
}

extern "C" fn interface_orientation(this: Id, _: Sel) -> isize {
    property_get(this, "orientation").unwrap_or(0) as isize
}

extern "C" fn not_resizing(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn is_locked(this: Id, _: Sel) -> bool {
    property_get(this, "locked").unwrap_or(0) != 0
}

extern "C" fn scene_locked(_this: Id, _: Sel) -> bool {
    LOCKED.load(Ordering::Relaxed)
}

extern "C" fn same(this: Id, _: Sel, _zone: usize) -> Id {
    runtime::send(this, "retain", &[])
}

// ----- Requests -----

fn refuse(handler: usize, code: isize, why: &str) {
    if handler != 0 {
        let error = extras::error("UISceneErrorDomain", code, why);
        call_block_later_releasing(handler, [error, 0, 0], vec![error]);
    }
}

extern "C" fn request(this: Id, _: Sel, preferences: Id, handler: usize) {
    if preferences == 0 {
        return;
    }
    let phone = runtime::class_named(PHONE_PREFERENCES);
    if runtime::send(preferences, "isKindOfClass:", &[phone]) & 0xFF == 0 {
        return refuse(handler, UNSUPPORTED, "An iPhone's windows can't be sized or placed");
    }
    let wanted = runtime::send(preferences, "interfaceOrientations", &[]);
    if wanted == 0 {
        return;
    }
    match turning::pick(wanted & turning::allowed()) {
        Some(orientation) => run_loop::post(run_loop::Work::Native(Box::new(move || {
            turning::turn(this, orientation);
        }))),
        None => refuse(handler, DENIED, "None of the requested orientations are supported"),
    }
}

/// The view controller on top may now allow other ways: turn if this one isn't among them.
extern "C" fn update_supported(_this: Id, _: Sel) {
    face_an_allowed_way();
}

/// Turns the interface if the screen on top doesn't allow the way it faces, as iOS does whenever a
/// screen appears.
pub(in crate::apple::screens) fn face_an_allowed_way() {
    let allowed = turning::allowed();
    let current = turning::current();
    if allowed & (1 << current) != 0 {
        follow_allowed(current, allowed);
        return;
    }
    if let Some(orientation) = turning::pick_for_top(allowed) {
        let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        let scene = runtime::send(runtime::send(app, "connectedScenes", &[]), "anyObject", &[]);
        turning::turn(scene, orientation);
    }
}

// ----- The orientation lock -----

extern "C" fn update_lock(this: Id, _: Sel) {
    let wanted = ask::<bool>(this, "prefersInterfaceOrientationLocked");
    if LOCKED.load(Ordering::Relaxed) == wanted {
        return;
    }
    let app = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let scene = runtime::send(runtime::send(app, "connectedScenes", &[]), "anyObject", &[]);
    changing(scene, || {
        LOCKED.store(wanted, Ordering::Relaxed);
        let before = TOLD.load(Ordering::Relaxed);
        if let Some(turn) = TURN_SCREEN.get() {
            turn(if wanted { STAY } else { before });
        }
    });
}

// ----- Preferences for other kinds of device -----

/// The Mac's frame and Vision's sizes: kept and given back; an iPhone refuses the request itself.
fn register_places() {
    methods(
        runtime::class_named("UIWindowSceneGeometryPreferencesMac"),
        &[
            ("initWithSystemFrame:", init_with_frame as usize),
            ("systemFrame", system_frame as usize),
            ("setSystemFrame:", set_frame as usize),
        ],
    );
    methods(
        runtime::class_named("UIWindowSceneGeometryPreferencesVision"),
        &[
            ("initWithSize:", init_with_size as usize),
            ("size", size_of::<0> as usize),
            ("setSize:", set_size_of::<0> as usize),
            ("minimumSize", size_of::<1> as usize),
            ("setMinimumSize:", set_size_of::<1> as usize),
            ("maximumSize", size_of::<2> as usize),
            ("setMaximumSize:", set_size_of::<2> as usize),
        ],
    );
}

const SIZE_KEYS: [[&str; 2]; 3] = [
    ["sizeWidth", "sizeHeight"],
    ["minimumWidth", "minimumHeight"],
    ["maximumWidth", "maximumHeight"],
];

extern "C" fn set_frame(this: Id, _: Sel, frame: Rect) {
    let Rect { origin, size } = frame;
    let Point { x, y } = origin;
    let Size { width, height } = size;
    for (key, value) in RECT_KEYS.into_iter().zip([x, y, width, height]) {
        property_set(this, key, value.to_bits());
    }
}

extern "C" fn init_with_frame(this: Id, selector: Sel, frame: Rect) -> Id {
    set_frame(this, selector, frame);
    this
}

extern "C" fn size_of<const WHICH: usize>(this: Id, _: Sel) -> Size {
    let [width, height] = SIZE_KEYS[WHICH].map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Size { width, height }
}

extern "C" fn set_size_of<const WHICH: usize>(this: Id, _: Sel, size: Size) {
    for (key, value) in SIZE_KEYS[WHICH].into_iter().zip([size.width, size.height]) {
        property_set(this, key, value.to_bits());
    }
}

extern "C" fn init_with_size(this: Id, selector: Sel, size: Size) -> Id {
    set_size_of::<0>(this, selector, size);
    this
}
