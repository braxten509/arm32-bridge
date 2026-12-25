//! Behaviors that pull and push screen elements: gravity, pushes and snaps.
//!
//! Used by `super::{behaviors, world}`. Uses `super::behaviors`, `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Push` and `Snap`, `register`, and the methods of `UIGravityBehavior`, `UIPushBehavior` and
//! `UISnapBehavior`.

use super::behaviors::{add_item, add_item_methods, change, read, Kind};
use super::{sound, sound_point, INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::sprite_kit::Vector;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIPushBehaviorModeInstantaneous`; the other one, 0, pushes all the time.
const AT_ONCE: isize = 1;
const USUAL_DAMPING: f64 = 0.5;

/// Which way something pulls or pushes, and how hard. The direction stays known while the strength is 0.
#[derive(Clone, Copy, Default)]
pub(super) struct Arrow {
    angle: f64,
    strength: f64,
}

/// What gravity does first: down, with a strength of 1.
pub(super) const DOWN: Arrow = Arrow {
    angle: std::f64::consts::FRAC_PI_2,
    strength: 1.0,
};

impl Arrow {
    pub(super) fn vector(self) -> Vector {
        // Straight down and up are to be just that.
        let clean = |part: f64| if part.abs() < 1e-15 { 0.0 } else { part };
        let (y, x) = self.angle.sin_cos();
        Vector {
            x: clean(x) * self.strength,
            y: clean(y) * self.strength,
        }
    }
}

#[derive(Clone, Default)]
pub(super) struct Push {
    pub(super) at_once: bool,
    /// It pushes, or will once: a push at once is spent afterwards.
    pub(super) is_spent: bool,
    pub(super) way: Arrow,
    /// Where it pushes the items that aren't pushed in the middle.
    pub(super) offsets: Vec<(Id, Point)>,
}

#[derive(Clone)]
pub(super) struct Snap {
    pub(super) to: Point,
    pub(super) damping: f64,
}

impl Default for Snap {
    fn default() -> Snap {
        Snap {
            to: Point { x: 0.0, y: 0.0 },
            damping: USUAL_DAMPING,
        }
    }
}

pub(super) fn register() {
    let arrow_methods = [
        ("angle", angle as usize),
        ("setAngle:", set_angle as usize),
        ("magnitude", magnitude as usize),
        ("setMagnitude:", set_magnitude as usize),
        ("setAngle:magnitude:", set_angle_and_magnitude as usize),
    ];
    let gravity = define_class("UIGravityBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    add_item_methods(gravity);
    methods(gravity, &arrow_methods);
    methods(
        gravity,
        &[
            ("gravityDirection", arrow as usize),
            ("setGravityDirection:", set_arrow as usize),
        ],
    );
    let push = define_class("UIPushBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    add_item_methods(push);
    methods(push, &arrow_methods);
    methods(
        push,
        &[
            ("initWithItems:mode:", init_with_mode as usize),
            ("mode", mode as usize),
            ("active", is_active as usize),
            ("isActive", is_active as usize),
            ("setActive:", set_active as usize),
            ("pushDirection", arrow as usize),
            ("setPushDirection:", set_arrow as usize),
            ("targetOffsetFromCenterForItem:", offset as usize),
            ("setTargetOffsetFromCenter:forItem:", set_offset as usize),
        ],
    );
    let snap = define_class("UISnapBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    methods(
        snap,
        &[
            ("initWithItem:snapToPoint:", init_snap as usize),
            ("damping", damping as usize),
            ("setDamping:", set_damping as usize),
            ("snapPoint", snap_point as usize),
            ("setSnapPoint:", set_snap_point as usize),
        ],
    );
}

// ----- Which way, and how hard -----

fn arrow_of(kind: &mut Kind) -> Option<&mut Arrow> {
    match kind {
        Kind::Gravity(way) => Some(way),
        Kind::Push(push) => Some(&mut push.way),
        _ => None,
    }
}

fn arrow_in(this: Id) -> Arrow {
    read(this, |state| {
        arrow_of(&mut state.kind).map_or(Arrow::default(), |arrow| *arrow)
    })
}

fn change_arrow(this: Id, action: impl FnOnce(&mut Arrow)) {
    change(this, |state| {
        if let Some(arrow) = arrow_of(&mut state.kind) {
            action(arrow);
        }
    });
}

extern "C" fn arrow(this: Id, _: Sel) -> Vector {
    arrow_in(this).vector()
}

extern "C" fn set_arrow(this: Id, _: Sel, value: Vector) {
    let (x, y) = (sound(value.x), sound(value.y));
    change_arrow(this, |arrow| {
        arrow.strength = x.hypot(y);
        if arrow.strength > 0.0 {
            arrow.angle = y.atan2(x);
        }
    });
}

extern "C" fn angle(this: Id, _: Sel) -> f64 {
    arrow_in(this).angle
}

extern "C" fn magnitude(this: Id, _: Sel) -> f64 {
    arrow_in(this).strength
}

extern "C" fn set_angle_and_magnitude(this: Id, _: Sel, angle: f64, magnitude: f64) {
    change_arrow(this, |arrow| {
        *arrow = Arrow {
            angle: sound(angle),
            strength: sound(magnitude),
        }
    });
}

extern "C" fn set_angle(this: Id, _: Sel, value: f64) {
    change_arrow(this, |arrow| arrow.angle = sound(value));
}

extern "C" fn set_magnitude(this: Id, _: Sel, value: f64) {
    change_arrow(this, |arrow| arrow.strength = sound(value));
}

// ----- Pushes -----

/// Runs `action` on a push's state; what isn't one has nothing to give.
fn push_of<Output: Default>(
    state: &mut super::behaviors::Behavior,
    action: impl FnOnce(&mut Push) -> Output,
) -> Output {
    match &mut state.kind {
        Kind::Push(push) => action(push),
        _ => Output::default(),
    }
}

extern "C" fn init_with_mode(this: Id, selector: Sel, items: Id, mode: isize) -> Id {
    let this = super::behaviors::init_with_items(this, selector, items);
    if this != 0 {
        read(this, |state| push_of(state, |push| push.at_once = mode == AT_ONCE));
    }
    this
}

extern "C" fn mode(this: Id, _: Sel) -> isize {
    read(this, |state| push_of(state, |push| isize::from(push.at_once)))
}

extern "C" fn is_active(this: Id, _: Sel) -> bool {
    read(this, |state| push_of(state, |push| !push.is_spent))
}

extern "C" fn set_active(this: Id, _: Sel, value: u8) {
    change(this, |state| push_of(state, |push| push.is_spent = value == 0));
}

extern "C" fn offset(this: Id, _: Sel, item: Id) -> Point {
    let found = read(this, |state| {
        push_of(state, |push| {
            push.offsets.iter().find(|(known, _)| *known == item).copied()
        })
    });
    found.map_or(Point { x: 0.0, y: 0.0 }, |(_, offset)| offset)
}

extern "C" fn set_offset(this: Id, _: Sel, value: Point, item: Id) {
    change(this, |state| {
        push_of(state, |push| {
            push.offsets.retain(|(known, _)| *known != item);
            push.offsets.push((item, sound_point(value)));
        })
    });
}

// ----- Snaps -----

extern "C" fn init_snap(this: Id, _: Sel, item: Id, to: Point) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 {
        add_item(this, item);
        set_snap_point(this, 0, to);
    }
    this
}

fn snap_of(this: Id) -> Snap {
    read(this, |state| match &state.kind {
        Kind::Snap(snap) => snap.clone(),
        _ => Snap::default(),
    })
}

fn change_snap(this: Id, action: impl FnOnce(&mut Snap)) {
    change(this, |state| {
        if let Kind::Snap(snap) = &mut state.kind {
            action(snap);
        }
    });
}

extern "C" fn damping(this: Id, _: Sel) -> f64 {
    snap_of(this).damping
}

extern "C" fn set_damping(this: Id, _: Sel, value: f64) {
    change_snap(this, |snap| snap.damping = sound(value).clamp(0.0, 1.0));
}

extern "C" fn snap_point(this: Id, _: Sel) -> Point {
    snap_of(this).to
}

extern "C" fn set_snap_point(this: Id, _: Sel, value: Point) {
    change_snap(this, |snap| snap.to = sound_point(value));
}
