//! `SKTransition` definitions, constructors, and incoming/outgoing pause flags.
//!
//! Used by `sprite_kit::register`, `state` (`ActiveTransition` and cleanup), `view` (starting
//! scene transitions), and `render` and `chip` (`moves`, the pictures a transition is made of).
//!
//! Uses `super::{bridge, state}`, `crate::apple::graphics::geometry`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `TransitionKind` and `TransitionSpec`, global transition table,
//! `cleanup_transitions`/`transition_spec`, `moves`, `register`, and Objective-C transition constructors.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bridge::read_color;
use super::state::ActiveTransition;
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::graphics::geometry::{Rect, Size};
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

/// What a transition moves about.
pub(super) enum Actor {
    Outgoing,
    Incoming,
    Color([f64; 3]),
}

/// One picture laid down during a transition.
pub(super) struct Step {
    pub(super) actor: Actor,
    /// In pixels from the top left.
    pub(super) rect: Rect,
    /// The left, bottom, right, and top of the part of the scene shown, from 0 to 1, with 0 at the top.
    pub(super) part: [f64; 4],
    pub(super) strength: f64,
}

/// The whole of a scene, or nothing where it is already behind something else.
fn whole(actor: Actor, rect: Rect, strength: f64) -> Step {
    Step {
        actor,
        rect,
        part: [0.0, 1.0, 1.0, 0.0],
        strength,
    }
}

/// The pictures that make up a transition at its present moment, from back to front.
pub(super) fn moves(transition: &ActiveTransition, size: Size) -> Vec<Step> {
    let progress = if transition.duration > 0.0 {
        (transition.elapsed / transition.duration).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let (width, height) = (size.width, size.height);
    let all = Rect::new(0.0, 0.0, width, height);
    // Shifts are whole pixels, so that moving pictures stay sharp.
    let shifted = |direction: isize, share: f64| {
        let (x, y) = match direction {
            0 => (0.0, height * share),
            1 => (0.0, -height * share),
            2 => (-width * share, 0.0),
            _ => (width * share, 0.0),
        };
        Rect::new(x.round(), y.round(), width, height)
    };
    use Actor::{Color, Incoming, Outgoing};
    use TransitionKind as Kind;
    match transition.kind {
        Kind::Fade | Kind::FadeWithColor => {
            let [red, green, blue, _] = transition.fade_color;
            let (shown, cover) = if progress < 0.5 {
                (Outgoing, progress * 2.0)
            } else {
                (Incoming, 2.0 - progress * 2.0)
            };
            vec![whole(shown, all, 1.0), whole(Color([red, green, blue]), all, cover)]
        }
        Kind::MoveIn(direction) => vec![
            whole(Outgoing, all, 1.0),
            whole(Incoming, shifted(direction, 1.0 - progress), 1.0),
        ],
        Kind::Push(direction) => vec![
            whole(Outgoing, shifted(direction, -progress), 1.0),
            whole(Incoming, shifted(direction, 1.0 - progress), 1.0),
        ],
        Kind::Reveal(direction) => vec![
            whole(Incoming, all, 1.0),
            whole(Outgoing, shifted(direction, -progress), 1.0),
        ],
        Kind::DoorsOpenHorizontal => with_doors(Incoming, || Outgoing, size, progress, true),
        Kind::DoorsOpenVertical => with_doors(Incoming, || Outgoing, size, progress, false),
        Kind::DoorsCloseHorizontal => with_doors(Outgoing, || Incoming, size, 1.0 - progress, true),
        Kind::DoorsCloseVertical => with_doors(Outgoing, || Incoming, size, 1.0 - progress, false),
        Kind::FlipHorizontal => vec![flipped(size, progress, true)],
        Kind::FlipVertical => vec![flipped(size, progress, false)],
        Kind::CrossFade => vec![whole(Outgoing, all, 1.0), whole(Incoming, all, progress)],
    }
}

/// `behind` in full, and before it the two halves of `door`, apart by the share `open` of the way.
fn with_doors(behind: Actor, door: fn() -> Actor, size: Size, open: f64, sideways: bool) -> Vec<Step> {
    let (width, height) = (size.width, size.height);
    let mut steps = vec![whole(behind, Rect::new(0.0, 0.0, width, height), 1.0)];
    let (half, away) = if sideways {
        (width * 0.5, (width * 0.5 * open).round())
    } else {
        (height * 0.5, (height * 0.5 * open).round())
    };
    let halves = if sideways {
        [
            (Rect::new(-away, 0.0, half, height), [0.0, 1.0, 0.5, 0.0]),
            (Rect::new(half + away, 0.0, half, height), [0.5, 1.0, 1.0, 0.0]),
        ]
    } else {
        [
            (Rect::new(0.0, -away, width, half), [0.0, 0.5, 1.0, 0.0]),
            (Rect::new(0.0, half + away, width, half), [0.0, 1.0, 1.0, 0.5]),
        ]
    };
    steps.extend(halves.map(|(rect, part)| Step {
        actor: door(),
        rect,
        part,
        strength: 1.0,
    }));
    steps
}

/// The scene that faces the viewer while both turn over, around a lying line or a standing one.
fn flipped(size: Size, progress: f64, around_lying_line: bool) -> Step {
    let shown = (progress * std::f64::consts::PI).cos();
    let actor = if shown > 0.0 { Actor::Outgoing } else { Actor::Incoming };
    let (width, height) = (size.width, size.height);
    let rect = if around_lying_line {
        let high = height * shown.abs();
        Rect::new(0.0, (height - high) * 0.5, width, high)
    } else {
        let wide = width * shown.abs();
        Rect::new((width - wide) * 0.5, 0.0, wide, height)
    };
    whole(actor, rect, 1.0)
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
            ("doorwayWithDuration:", transition_doors_open_horizontal as usize),
            ("transitionWithCIFilter:duration:", transition_filter as usize),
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

/// A game's own filter between two scenes isn't drawn; they fade over instead.
extern "C" fn transition_filter(class: Class, selector: Sel, _filter: Id, duration: f64) -> Id {
    transition_cross_fade(class, selector, duration)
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
