//! `SKTransition` definitions, constructors, and incoming/outgoing pause flags.
//!
//! Used by `sprite_kit::register`, `state` (`ActiveTransition` and cleanup), `view` (starting
//! scene transitions), and `render` (blending outgoing and incoming scene frames).
//!
//! Uses `super::bridge`, `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `TransitionKind` and `TransitionSpec`, global transition table,
//! `cleanup_transitions`/`transition_spec`/`register`, and Objective-C transition constructors.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bridge::read_color;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Visual style of an `SKTransition`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TransitionKind {
    CrossFade,
    Fade,
    FadeWithColor,
    FlipHorizontal,
    FlipVertical,
    Reveal(isize),
    MoveIn(isize),
    Push(isize),
    DoorsOpenHorizontal,
    DoorsOpenVertical,
    DoorsCloseHorizontal,
    DoorsCloseVertical,
}

/// Configuration stored on an `SKTransition` instance.
#[derive(Clone)]
pub(super) struct TransitionSpec {
    pub(super) kind: TransitionKind,
    pub(super) duration: f64,
    pub(super) fade_color: [f64; 4],
    pub(super) pauses_incoming: bool,
    pub(super) pauses_outgoing: bool,
}

static TRANSITIONS: Mutex<Option<HashMap<Id, TransitionSpec>>> = Mutex::new(None);

/// Removes `object` from the transition table on deallocation.
pub(super) fn cleanup_transitions(object: Id) {
    if let Some(map) = TRANSITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
}

/// Returns the stored `TransitionSpec` for `transition`, if any.
pub(super) fn transition_spec(transition: Id) -> Option<TransitionSpec> {
    TRANSITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&transition).cloned())
}

/// Registers `SKTransition` and its factory and pause-flag methods.
pub(super) fn register() {
    let transition_class = define_class("SKTransition", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        transition_class,
        &[
            ("crossFadeWithDuration:", transition_cross_fade as usize),
            ("fadeWithDuration:", transition_fade as usize),
            ("fadeWithColor:duration:", transition_fade_color as usize),
            ("flipHorizontalWithDuration:", transition_flip_horizontal as usize),
            ("flipVerticalWithDuration:", transition_flip_vertical as usize),
            ("revealWithDirection:duration:", transition_reveal as usize),
            ("moveInWithDirection:duration:", transition_move_in as usize),
            ("pushWithDirection:duration:", transition_push as usize),
            (
                "doorsOpenHorizontalWithDuration:",
                transition_doors_open_horizontal as usize,
            ),
            (
                "doorsOpenVerticalWithDuration:",
                transition_doors_open_vertical as usize,
            ),
            (
                "doorsCloseHorizontalWithDuration:",
                transition_doors_close_horizontal as usize,
            ),
            (
                "doorsCloseVerticalWithDuration:",
                transition_doors_close_vertical as usize,
            ),
        ],
    );
    methods(
        transition_class,
        &[
            ("pausesIncomingScene", transition_pauses_incoming as usize),
            ("setPausesIncomingScene:", transition_set_pauses_incoming as usize),
            ("pausesOutgoingScene", transition_pauses_outgoing as usize),
            ("setPausesOutgoingScene:", transition_set_pauses_outgoing as usize),
        ],
    );
}

fn make_transition(kind: TransitionKind, duration: f64, fade_color: [f64; 4]) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKTransition"));
    TRANSITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            instance,
            TransitionSpec {
                kind,
                duration: duration.max(0.0),
                fade_color,
                pauses_incoming: true,
                pauses_outgoing: true,
            },
        );
    instance
}

extern "C" fn transition_cross_fade(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::CrossFade, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_fade(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::Fade, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_fade_color(_class: Class, _selector: Sel, color: Id, duration: f64) -> Id {
    let rgba = read_color(color, [0.0, 0.0, 0.0, 1.0]);
    make_transition(TransitionKind::FadeWithColor, duration, rgba)
}

extern "C" fn transition_flip_horizontal(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::FlipHorizontal, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_flip_vertical(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::FlipVertical, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_reveal(_class: Class, _selector: Sel, direction: isize, duration: f64) -> Id {
    make_transition(TransitionKind::Reveal(direction), duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_move_in(_class: Class, _selector: Sel, direction: isize, duration: f64) -> Id {
    make_transition(TransitionKind::MoveIn(direction), duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_push(_class: Class, _selector: Sel, direction: isize, duration: f64) -> Id {
    make_transition(TransitionKind::Push(direction), duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_doors_open_horizontal(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::DoorsOpenHorizontal, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_doors_open_vertical(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::DoorsOpenVertical, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_doors_close_horizontal(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::DoorsCloseHorizontal, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_doors_close_vertical(_class: Class, _selector: Sel, duration: f64) -> Id {
    make_transition(TransitionKind::DoorsCloseVertical, duration, [0.0, 0.0, 0.0, 1.0])
}

extern "C" fn transition_pauses_incoming(this: Id, _selector: Sel) -> bool {
    transition_spec(this).is_none_or(|spec| spec.pauses_incoming)
}

extern "C" fn transition_set_pauses_incoming(this: Id, _selector: Sel, value: u8) {
    if let Some(spec) = TRANSITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
    {
        spec.pauses_incoming = value != 0;
    }
}

extern "C" fn transition_pauses_outgoing(this: Id, _selector: Sel) -> bool {
    transition_spec(this).is_none_or(|spec| spec.pauses_outgoing)
}

extern "C" fn transition_set_pauses_outgoing(this: Id, _selector: Sel, value: u8) {
    if let Some(spec) = TRANSITIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.get_mut(&this))
    {
        spec.pauses_outgoing = value != 0;
    }
}
