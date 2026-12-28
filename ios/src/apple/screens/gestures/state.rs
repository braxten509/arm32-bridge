//! Gesture recognizer state records, global lookup tables, and Objective-C properties.
//!
//! Used by sibling `dispatch`, `methods`, `rules`, and `gestures_tests` to inspect and update
//! recognizer state, read per-object configuration properties, and serialize main-thread access.
//!
//! Uses `screens::touch::view_to_window`, `core_data::run_loop`, `graphics::geometry`,
//! `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `UIGestureRecognizerState` and rule constants, global state tables,
//! `Kind`/`Finger`/`Recognizer`/`Settings` types, shared helpers, and property definitions.

use std::collections::HashMap;
use std::sync::Mutex;

use super::super::touch::view_to_window;
#[cfg(feature = "own_tests")]
use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::{invert, Point, Transform, IDENTITY};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{lock, Class, Id, Sel};

/// `UIGestureRecognizerStatePossible`.
pub const POSSIBLE: isize = 0;
/// `UIGestureRecognizerStateBegan`.
pub const BEGAN: isize = 1;
/// `UIGestureRecognizerStateChanged`.
pub const CHANGED: isize = 2;
/// `UIGestureRecognizerStateEnded` (`UIGestureRecognizerStateRecognized`).
pub const ENDED: isize = 3;
/// `UIGestureRecognizerStateCancelled`.
pub const CANCELLED: isize = 4;
/// `UIGestureRecognizerStateFailed`.
pub const FAILED: isize = 5;

/// Points a finger may move and still qualify as a long press.
pub(super) const ALLOWED_MOVEMENT: f64 = 10.0;
/// Points a finger may move and still qualify as a tap (`UITapGestureRecognizer`).
const TAP_ALLOWED_MOVEMENT: f64 = 45.0;
/// Points fingers must move before a pan or pinch begins.
pub(super) const PAN_START: f64 = 10.0;
/// Distance in points a swipe must travel along its direction.
pub(super) const SWIPE_DISTANCE: f64 = 50.0;
/// Maximum duration in seconds for a swipe gesture.
pub(super) const SWIPE_TIME: f64 = 0.5;
/// Maximum pause in seconds between taps of a multi-tap gesture.
pub(super) const TAP_GAP: f64 = 0.35;
/// Default `minimumPressDuration` for `UILongPressGestureRecognizer`.
pub(super) const DEFAULT_PRESS_DURATION: f64 = 0.5;

pub(super) const SWIPE_RIGHT: isize = 1;
pub(super) const SWIPE_LEFT: isize = 2;
pub(super) const SWIPE_UP: isize = 4;
pub(super) const SWIPE_DOWN: isize = 8;
pub(super) const RECOGNIZER_INSTANCE_SIZE: usize = 8;

pub(super) static RECOGNIZERS: Mutex<Option<HashMap<Id, Recognizer>>> = Mutex::new(None);
/// Each view's attached recognizers in the order they were added.
pub(super) static VIEWS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);
/// Recognizers currently tracking each active finger identifier.
pub(super) static FINGERS: Mutex<Option<HashMap<i32, Vec<Id>>>> = Mutex::new(None);
/// Fingers whose touches are held back from views, paired with the delaying recognizers and start time.
pub(super) static HOLDS: Mutex<Option<HashMap<i32, (Vec<Id>, f64)>>> = Mutex::new(None);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Kind {
    Tap,
    Pan,
    Swipe,
    LongPress,
    Pinch,
    Rotation,
    /// A plain `UIGestureRecognizer` or custom game subclass that manages its own state.
    Plain,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Finger {
    pub(super) start: Point,
    pub(super) now: Point,
}

pub(super) struct Recognizer {
    pub(super) kind: Kind,
    pub(super) view: Id,
    pub(super) targets: Vec<(Id, Sel)>,
    pub(super) state: isize,
    /// Active fingers tracked by this recognizer in window points.
    pub(super) fingers: HashMap<i32, Finger>,
    /// Maximum simultaneous finger count reached in the current sequence.
    pub(super) most_fingers: usize,
    pub(super) began_at: f64,
    /// Last centroid with its timestamp, paired with smoothed velocity in points per second.
    pub(super) last: (Point, f64),
    pub(super) velocity: Point,
    /// Translation origin in window points (centroid at start, updated by `setTranslation:inView:`).
    pub(super) origin: Point,
    /// Completed taps so far and when the previous tap ended.
    pub(super) taps: usize,
    pub(super) last_tap: f64,
    /// Starting two-finger `(distance, angle)` and base scale/rotation for pinch and rotation.
    pub(super) start_spread: Option<(f64, f64)>,
    pub(super) spread_base: f64,
    pub(super) scale: f64,
    pub(super) rotation: f64,
    /// Timestamp when this recognizer last recognized, used by failure requirements.
    pub(super) recognized_at: f64,
    /// Other recognizers that must fail before this one can recognize.
    pub(super) requires: Vec<Id>,
    /// Deferred target state while waiting for required recognizers to fail.
    pub(super) waiting: Option<isize>,
    /// Timestamp when the deferred sequence began.
    pub(super) wait_since: f64,
    /// Those that must fail first in this sequence only, as a delegate or a subclass said.
    pub(super) requires_now: Vec<Id>,
    /// Views hit by touches in this sequence, queried via `gestureRecognizerShouldBegin:`.
    pub(super) touch_views: Vec<Id>,
    /// How far the middle of the fingers went with the last move, in window points.
    pub(super) last_step: Point,
    /// The scroll view that made this recognizer and is moved by it.
    pub(super) scroll: Id,
}

impl Recognizer {
    pub(super) fn new(kind: Kind) -> Recognizer {
        Recognizer {
            kind,
            view: 0,
            targets: Vec::new(),
            state: POSSIBLE,
            fingers: HashMap::new(),
            most_fingers: 0,
            began_at: 0.0,
            last: (Point::default(), 0.0),
            velocity: Point::default(),
            origin: Point::default(),
            taps: 0,
            last_tap: f64::NEG_INFINITY,
            start_spread: None,
            spread_base: 1.0,
            scale: 1.0,
            rotation: 0.0,
            recognized_at: f64::NEG_INFINITY,
            requires: Vec::new(),
            waiting: None,
            wait_since: 0.0,
            requires_now: Vec::new(),
            touch_views: Vec::new(),
            last_step: Point::default(),
            scroll: 0,
        }
    }

    pub(super) fn centroid(&self) -> Point {
        let count = self.fingers.len().max(1) as f64;
        let (x, y) = self
            .fingers
            .values()
            .fold((0.0, 0.0), |(x, y), finger| (x + finger.now.x, y + finger.now.y));
        Point {
            x: x / count,
            y: y / count,
        }
    }

    /// Returns distance and angle between the first two active fingers sorted by finger number.
    pub(super) fn spread(&self) -> Option<(f64, f64)> {
        let mut keys: Vec<&i32> = self.fingers.keys().collect();
        keys.sort();
        let (first, second) = (
            self.fingers.get(keys.first()?)?.now,
            self.fingers.get(keys.get(1)?)?.now,
        );
        Some((
            (second.x - first.x).hypot(second.y - first.y),
            (second.y - first.y).atan2(second.x - first.x),
        ))
    }

    pub(super) fn farthest_move(&self) -> f64 {
        self.fingers
            .values()
            .map(|finger| (finger.now.x - finger.start.x).hypot(finger.now.y - finger.start.y))
            .fold(0.0, f64::max)
    }

    pub(super) fn active(&self) -> bool {
        matches!(self.state, BEGAN | CHANGED)
    }

    /// Whether others must fail before this one recognizes.
    pub(super) fn waits(&self) -> bool {
        !self.requires.is_empty() || !self.requires_now.is_empty()
    }

    /// Reports whether the recognizer has fingers, waits for another tap or for others to fail.
    pub(super) fn pending(&self) -> bool {
        !self.fingers.is_empty() || self.taps > 0 || self.waiting.is_some()
    }

    /// Reports whether the recognizer has neither recognized nor failed in the current sequence.
    pub(super) fn undecided(&self) -> bool {
        self.state == POSSIBLE && self.pending()
    }

    /// Anchors subsequent pinch or rotation changes to the current finger spread and value.
    pub(super) fn rebase_spread(&mut self) {
        self.start_spread = self.spread();
        self.spread_base = if self.kind == Kind::Rotation {
            self.rotation
        } else {
            self.scale
        };
    }
}

/// Recognizer configuration snapshot read before running pure recognition rules.
pub(super) struct Settings {
    pub(super) taps: isize,
    /// Taps a long press wants before the finger stays down.
    pub(super) taps_before: isize,
    pub(super) touches: isize,
    pub(super) min_touches: isize,
    pub(super) max_touches: isize,
    pub(super) direction: isize,
    pub(super) press: f64,
    pub(super) movement: f64,
    /// Linear window-to-view transform (rotation and scale only) for judging swipe directions.
    pub(super) view_from_window: Transform,
}

pub(super) fn with<Output>(recognizer: Id, action: impl FnOnce(&mut Recognizer) -> Output) -> Option<Output> {
    RECOGNIZERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .get_mut(&recognizer)
        .map(action)
}

pub(super) fn kind_of(object: Id) -> Kind {
    let runtime_state = lock();
    let class = runtime_state.class_of(object);
    let matches_class = |name: &str| {
        runtime_state
            .by_name
            .get(name)
            .is_some_and(|&candidate| runtime_state.is_subclass(class, candidate))
    };
    if matches_class("UITapGestureRecognizer") {
        Kind::Tap
    } else if matches_class("UIPanGestureRecognizer") {
        Kind::Pan
    } else if matches_class("UISwipeGestureRecognizer") {
        Kind::Swipe
    } else if matches_class("UILongPressGestureRecognizer") {
        Kind::LongPress
    } else if matches_class("UIPinchGestureRecognizer") {
        Kind::Pinch
    } else if matches_class("UIRotationGestureRecognizer") {
        Kind::Rotation
    } else {
        Kind::Plain
    }
}

/// Ensures a `Recognizer` record exists for objects created via plain `alloc`/`init`.
pub(super) fn ensure(recognizer: Id) {
    let kind = kind_of(recognizer);
    RECOGNIZERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(recognizer)
        .or_insert_with(|| Recognizer::new(kind));
}

/// Starts an object that is being made with a new record: the last one at its address may have left its own.
pub(super) fn start(recognizer: Id) {
    let kind = kind_of(recognizer);
    RECOGNIZERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(recognizer, Recognizer::new(kind));
    let is_screen_edge = {
        let runtime_state = lock();
        let class = runtime_state.class_of(recognizer);
        runtime_state
            .by_name
            .get("UIScreenEdgePanGestureRecognizer")
            .is_some_and(|&edge| runtime_state.is_subclass(class, edge))
    };
    if is_screen_edge {
        if property_get(recognizer, "delaysTouchesBegan").is_none() {
            set_delays_began(recognizer, 0, 1);
        }
        if property_get(recognizer, "maximumNumberOfTouches").is_none() {
            set_maximum_touches(recognizer, 0, 1);
        }
    }
}

/// Lets go of what is kept about a recognizer that ends.
pub(super) fn end(recognizer: Id) {
    if let Some(all) = RECOGNIZERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        all.remove(&recognizer);
        for record in all.values_mut() {
            record.requires.retain(|&other| other != recognizer);
            record.requires_now.retain(|&other| other != recognizer);
        }
    }
    if let Some(fingers) = FINGERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        for list in fingers.values_mut() {
            list.retain(|&other| other != recognizer);
        }
    }
    if let Some(holds) = HOLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        for (list, _) in holds.values_mut() {
            list.retain(|&other| other != recognizer);
        }
    }
}

/// The most fingers a pan takes unless told otherwise.
const MOST_TOUCHES: isize = u32::MAX as isize;

pub(super) fn setting(object: Id, key: &'static str, default: isize) -> isize {
    property_get(object, key).map(|value| value as isize).unwrap_or(default)
}

pub(super) fn settings_of(recognizer: Id) -> Settings {
    Settings {
        taps: setting(recognizer, "numberOfTapsRequired", 1).max(1),
        taps_before: setting(recognizer, "numberOfTapsRequired", 0).max(0),
        touches: setting(recognizer, "numberOfTouchesRequired", 1).max(1),
        min_touches: setting(recognizer, "minimumNumberOfTouches", 1).max(1),
        max_touches: setting(recognizer, "maximumNumberOfTouches", MOST_TOUCHES),
        direction: setting(recognizer, "direction", SWIPE_RIGHT),
        press: press_duration(recognizer, 0),
        movement: allowed_movement(recognizer, 0),
        view_from_window: match with(recognizer, |record| record.view).unwrap_or(0) {
            0 => IDENTITY,
            view => invert(Transform {
                tx: 0.0,
                ty: 0.0,
                ..view_to_window(view)
            })
            .unwrap_or(IDENTITY),
        },
    }
}

pub(super) fn holding(finger: i32) -> bool {
    HOLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|holds| holds.contains_key(&finger))
}

/// Serializes recognizer transitions on the main loop during multi-threaded tests.
pub(super) fn on_main<Output>(work: impl FnOnce() -> Output) -> Output {
    #[cfg(feature = "own_tests")]
    if crate::own_tests::running() {
        return run_loop::as_main(work);
    }
    work()
}

pub(super) fn is_enabled(recognizer: Id) -> bool {
    enabled(recognizer, 0)
}

pub(super) fn set_enabled_flag(recognizer: Id, selector: Sel, value: u8) {
    set_enabled_raw(recognizer, selector, value);
}

pub(super) fn cancels_touches_in_view(recognizer: Id) -> bool {
    cancels_touches(recognizer, 0)
}

pub(super) fn delays_touches_began(recognizer: Id) -> bool {
    delays_began(recognizer, 0)
}

pub(super) fn delays_touches_ended(recognizer: Id) -> bool {
    delays_ended(recognizer, 0)
}

pub(super) fn delegate_of(recognizer: Id) -> Id {
    delegate(recognizer, 0)
}

pub(super) fn allowed_movement_of(recognizer: Id) -> f64 {
    if kind_of(recognizer) == Kind::Tap {
        tap_allowed_movement(recognizer, 0)
    } else {
        allowed_movement(recognizer, 0)
    }
}

#[cfg(feature = "own_tests")]
pub(super) fn set_taps_required_for_test(recognizer: Id, taps: isize) {
    set_taps_required(recognizer, 0, taps);
}

/// Registers Objective-C property accessors across `UIGestureRecognizer` and its subclasses.
pub(super) fn register_properties(base: Class, tap: Class, pan: Class, swipe: Class, press: Class) {
    methods(
        base,
        &[
            ("isEnabled", enabled as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("cancelsTouchesInView", cancels_touches as usize),
            ("setCancelsTouchesInView:", set_cancels_touches as usize),
            ("delaysTouchesBegan", delays_began as usize),
            ("setDelaysTouchesBegan:", set_delays_began as usize),
            ("delaysTouchesEnded", delays_ended as usize),
            ("setDelaysTouchesEnded:", set_delays_ended as usize),
        ],
    );
    methods(
        tap,
        &[
            ("numberOfTapsRequired", taps_required as usize),
            ("setNumberOfTapsRequired:", set_taps_required as usize),
            ("numberOfTouchesRequired", touches_required as usize),
            ("setNumberOfTouchesRequired:", set_touches_required as usize),
            ("allowableMovement", tap_allowed_movement as usize),
            ("setAllowableMovement:", set_tap_allowed_movement as usize),
        ],
    );
    methods(
        pan,
        &[
            ("minimumNumberOfTouches", minimum_touches as usize),
            ("setMinimumNumberOfTouches:", set_minimum_touches as usize),
            ("maximumNumberOfTouches", maximum_touches as usize),
            ("setMaximumNumberOfTouches:", set_maximum_touches as usize),
        ],
    );
    methods(
        swipe,
        &[
            ("direction", direction as usize),
            ("setDirection:", set_direction as usize),
            ("numberOfTouchesRequired", touches_required as usize),
            ("setNumberOfTouchesRequired:", set_touches_required as usize),
        ],
    );
    methods(
        press,
        &[
            ("minimumPressDuration", press_duration as usize),
            ("setMinimumPressDuration:", set_press_duration as usize),
            ("allowableMovement", allowed_movement as usize),
            ("setAllowableMovement:", set_allowed_movement as usize),
            ("numberOfTouchesRequired", touches_required as usize),
            ("setNumberOfTouchesRequired:", set_touches_required as usize),
            ("numberOfTapsRequired", taps_before_press as usize),
            ("setNumberOfTapsRequired:", set_taps_before_press as usize),
        ],
    );
}

define_property!(enabled, set_enabled_raw, "gestureEnabled", bool, true);
define_property!(cancels_touches, set_cancels_touches, "cancelsTouchesInView", bool, true);
define_property!(delays_began, set_delays_began, "delaysTouchesBegan", bool, false);
define_property!(delays_ended, set_delays_ended, "delaysTouchesEnded", bool, true);
define_property!(delegate, set_delegate, "gestureDelegate", assign, 0);
define_property!(taps_required, set_taps_required, "numberOfTapsRequired", isize, 1);
// Taps that come before the finger stays down.
define_property!(
    taps_before_press,
    set_taps_before_press,
    "numberOfTapsRequired",
    isize,
    0
);
define_property!(
    touches_required,
    set_touches_required,
    "numberOfTouchesRequired",
    isize,
    1
);
define_property!(minimum_touches, set_minimum_touches, "minimumNumberOfTouches", isize, 1);
define_property!(
    maximum_touches,
    set_maximum_touches,
    "maximumNumberOfTouches",
    isize,
    MOST_TOUCHES
);
define_property!(direction, set_direction, "direction", isize, SWIPE_RIGHT);
define_property!(
    press_duration,
    set_press_duration,
    "minimumPressDuration",
    f64,
    DEFAULT_PRESS_DURATION
);
define_property!(
    allowed_movement,
    set_allowed_movement,
    "allowableMovement",
    f64,
    ALLOWED_MOVEMENT
);
define_property!(
    tap_allowed_movement,
    set_tap_allowed_movement,
    "allowableMovement",
    f64,
    TAP_ALLOWED_MOVEMENT
);
