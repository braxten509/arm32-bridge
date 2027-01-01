//! `UIPencilInteraction` (the stylus buttons), Scribble, dictation phrases and looking to dictate.
//!
//! Used by `super::register`; `controls::presses` passes on the stylus buttons. Uses `shared`, `core_data` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the interactions that are in views, the stylus buttons, and the
//! tap and squeeze.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use crate::apple::core_data::run_loop;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::helpers::{get_id, object_dealloc};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods, register_protocol};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Android's `KEYCODE_STYLUS_BUTTON_PRIMARY` to `_TAIL`.
const PRIMARY_BUTTON: i32 = 308;
const TAIL_BUTTON: i32 = 311;
const SECONDARY_BUTTON: i32 = 309;
/// `UIPencilInteractionPhase`
const BEGAN: isize = 0;
const CANCELLED: isize = 3;
const ENDED: isize = 2;
/// `UIPencilPreferredAction`: what a double tap and a squeeze do unless the player chose otherwise.
const SWITCH_ERASER: isize = 1;
const SHOW_PALETTE: isize = 5;

const CLASSES: &[Described] = &[
    Described {
        name: "UIDictationPhrase",
        properties: &[("text", Copied), ("alternativeInterpretations", Copied)],
        ..BARE
    },
    Described {
        name: "UILookToDictateInteraction",
        properties: &[("delegate", Weak), ("view", Weak), ("enabled", Flag(true))],
        ..BARE
    },
];

/// The pencil interactions that are in views now.
static INSTALLED: Mutex<Vec<Id>> = Mutex::new(Vec::new());
/// Whether a secondary stylus squeeze button is currently held down.
static SQUEEZE_HELD: AtomicBool = AtomicBool::new(false);

fn installed() -> std::sync::MutexGuard<'static, Vec<Id>> {
    INSTALLED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    register_protocol(
        "UIPencilInteractionDelegate",
        &[
            ("pencilInteractionDidTap:", "v@:@"),
            ("pencilInteraction:didReceiveTap:", "v@:@@"),
            ("pencilInteraction:didReceiveSqueeze:", "v@:@@"),
        ],
    );
    register_protocol(
        "UIScribbleInteractionDelegate",
        &[
            ("scribbleInteraction:shouldBeginAtLocation:", "B@:@{CGPoint=dd}"),
            ("scribbleInteractionShouldDelayFocus:", "B@:@"),
            ("scribbleInteractionWillBeginWriting:", "v@:@"),
            ("scribbleInteractionDidFinishWriting:", "v@:@"),
        ],
    );
    register_protocol(
        "UIIndirectScribbleInteractionDelegate",
        &[
            (
                "indirectScribbleInteraction:requestElementsInRect:completion:",
                "v@:@{CGRect={CGPoint=dd}{CGSize=dd}}@?",
            ),
            ("indirectScribbleInteraction:isElementFocused:", "B@:@@"),
            (
                "indirectScribbleInteraction:frameForElement:",
                "{CGRect={CGPoint=dd}{CGSize=dd}}@:@@",
            ),
            (
                "indirectScribbleInteraction:focusElementIfNeeded:referencePoint:completion:",
                "v@:@@{CGPoint=dd}@?",
            ),
            ("indirectScribbleInteraction:shouldDelayFocusForElement:", "B@:@@"),
            ("indirectScribbleInteraction:willBeginWritingInElement:", "v@:@@"),
            ("indirectScribbleInteraction:didFinishWritingInElement:", "v@:@@"),
        ],
    );
    describe(CLASSES);
    for name in [
        "UILookToDictateInteraction",
        "UIScribbleInteraction",
        "UIIndirectScribbleInteraction",
    ] {
        let class = define_class(name, "NSObject", 8);
        methods(
            class,
            &[
                ("initWithDelegate:", init as usize),
                ("delegate", delegate as usize),
                ("view", view as usize),
                ("willMoveToView:", will_move as usize),
                ("didMoveToView:", did_move as usize),
                // No handwriting is recognized here, so none is ever being handled.
                ("isHandlingWriting", no as usize),
            ],
        );
    }
    class_methods(
        runtime::class_named("UIScribbleInteraction"),
        &[("isPencilInputExpected", no_class as usize)],
    );
    register_pencil();
    register_events();
}

extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn no_class(_: Class, _: Sel) -> bool {
    false
}

extern "C" fn yes_class(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init(this: Id, _: Sel, delegate: Id) -> Id {
    property_set(this, "delegate", delegate as u64);
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    get_id(this, "view")
}

extern "C" fn will_move(_: Id, _: Sel, _view: Id) {}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

// ----- The pencil -----

fn register_pencil() {
    let class = define_class("UIPencilInteraction", "NSObject", 8);
    class_methods(
        class,
        &[
            ("preferredTapAction", preferred_tap as usize),
            ("preferredSqueezeAction", preferred_squeeze as usize),
            ("prefersPencilOnlyDrawing", no_class as usize),
            ("prefersHoverToolPreview", yes_class as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithDelegate:", init as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isEnabled", is_enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("view", view as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", pencil_did_move as usize),
            ("dealloc", dealloc as usize),
        ],
    );
}

extern "C" fn preferred_tap(_: Class, _: Sel) -> isize {
    SWITCH_ERASER
}

extern "C" fn preferred_squeeze(_: Class, _: Sel) -> isize {
    SHOW_PALETTE
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn is_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "enabled") != Some(0)
}

extern "C" fn set_enabled(this: Id, _: Sel, on: bool) {
    property_set(this, "enabled", u64::from(on));
}

extern "C" fn pencil_did_move(this: Id, selector: Sel, view: Id) {
    did_move(this, selector, view);
    let mut all = installed();
    all.retain(|&known| known != this);
    if view != 0 {
        all.push(this);
    }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    installed().retain(|&known| known != this);
    object_dealloc(this, selector);
}

// ----- The stylus buttons -----

/// Takes a key event if it is a stylus button's; whether it was.
pub(in crate::apple::screens::controls) fn stylus_key(code: i32, down: bool, repeated: bool, cancelled: bool) -> bool {
    if !(PRIMARY_BUTTON..=TAIL_BUTTON).contains(&code) {
        return false;
    }
    if code == SECONDARY_BUTTON && !repeated {
        SQUEEZE_HELD.store(down, Ordering::Relaxed);
    }
    let live: Vec<Id> = installed()
        .iter()
        .map(|&interaction| counted::retain(interaction))
        .collect();
    for interaction in live {
        let shown = get_id(interaction, "view");
        let delegate = get_id(interaction, "delegate");
        let enabled = property_get(interaction, "enabled") != Some(0);
        if enabled && delegate != 0 && shown != 0 && runtime::send(shown, "window", &[]) != 0 {
            if code == SECONDARY_BUTTON {
                if !repeated {
                    let phase = match (down, cancelled) {
                        (true, _) => BEGAN,
                        (false, false) => ENDED,
                        (false, true) => CANCELLED,
                    };
                    squeezed(interaction, delegate, phase);
                }
            } else if !down && !cancelled {
                tapped(interaction, delegate);
            }
        }
        counted::release(interaction);
    }
    true
}

/// Cancels any held stylus squeeze gesture when window focus is lost.
#[cfg(target_os = "android")]
pub(in crate::apple::screens::controls) fn cancel_stylus() {
    if SQUEEZE_HELD.swap(false, Ordering::Relaxed) {
        stylus_key(SECONDARY_BUTTON, false, false, true);
    }
}

// ----- The tap and squeeze -----

fn register_events() {
    for name in ["UIPencilInteractionTap", "UIPencilInteractionSqueeze"] {
        let class = define_class(name, "NSObject", 8);
        methods(
            class,
            &[
                ("timestamp", timestamp as usize),
                ("hoverPose", hover_pose as usize),
                ("phase", phase as usize),
            ],
        );
    }
    let pose = define_class("UIPencilHoverPose", "NSObject", 8);
    methods(
        pose,
        &[
            ("location", location as usize),
            ("altitudeAngle", upright as usize),
            ("azimuthAngle", flat as usize),
            ("azimuthUnitVector", ahead as usize),
            ("rollAngle", flat as usize),
            ("zOffset", flat as usize),
        ],
    );
}

extern "C" fn timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, "timestamp").map_or(0.0, f64::from_bits)
}

/// A stylus button tells nothing of where the pen is.
extern "C" fn hover_pose(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn phase(this: Id, _: Sel) -> isize {
    property_get(this, "phase").map_or(0, |phase| phase as isize)
}

extern "C" fn location(_: Id, _: Sel) -> Point {
    Point::default()
}

extern "C" fn upright(_: Id, _: Sel) -> f64 {
    std::f64::consts::FRAC_PI_2
}

extern "C" fn flat(_: Id, _: Sel) -> f64 {
    0.0
}

/// A vector pointing along the view's x axis.
extern "C" fn ahead(_: Id, _: Sel) -> Point {
    Point { x: 1.0, y: 0.0 }
}

/// An owned tap or squeeze that happened now.
fn event(class: &str) -> Id {
    let made = runtime::alloc_instance(runtime::class_named(class));
    property_set(made, "timestamp", run_loop::media_time().to_bits());
    made
}

fn tapped(interaction: Id, delegate: Id) {
    if runtime::responds(delegate, "pencilInteraction:didReceiveTap:") {
        let tap = event("UIPencilInteractionTap");
        runtime::send(delegate, "pencilInteraction:didReceiveTap:", &[interaction, tap]);
        counted::release(tap);
    } else if runtime::responds(delegate, "pencilInteractionDidTap:") {
        runtime::send(delegate, "pencilInteractionDidTap:", &[interaction]);
    }
}

fn squeezed(interaction: Id, delegate: Id, phase: isize) {
    if runtime::responds(delegate, "pencilInteraction:didReceiveSqueeze:") {
        let squeeze = event("UIPencilInteractionSqueeze");
        property_set(squeeze, "phase", phase as u64);
        runtime::send(
            delegate,
            "pencilInteraction:didReceiveSqueeze:",
            &[interaction, squeeze],
        );
        counted::release(squeeze);
    }
}
