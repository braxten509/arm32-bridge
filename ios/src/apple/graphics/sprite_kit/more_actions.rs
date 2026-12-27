//! `SKAction`s that follow a path, resize, change speed or mass, push a body, steer a sound, or call a method.
//!
//! Used by `action` (which holds a `MoreKind` like any other kind, and reverses it) and
//! `action_effects` (which applies one each frame).
//!
//! Uses `super::{action, newer_calls, pushes, sound_nodes, state}`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`. The rules, also those for playing
//! backwards, were read from Apple's answers.
//!
//! Main parts, in order: the kinds, `Route` (a path measured by length), what each kind does in a
//! frame, and the factory methods.

use std::f64::consts::FRAC_PI_2;
use std::sync::Arc;

use super::action::{make_action, ActionKind, ActionSpec};
use super::bridge::RetainedObject;
use super::newer_calls::Dial;
use super::pushes::{change_mass, mass_of, push, turn};
use super::sound_nodes::SoundKind;
use super::state::{NODES, SPRITES};
use super::warp_and_reach::{apply_reach, apply_warp, ReachTarget};
use super::Vector;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::object::class_methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// A path as straight pieces, each point with its distance from the start.
pub(super) struct Route {
    points: Vec<(f64, Point)>,
}

/// How an action pushes: a whole push shared out over its time, or a steady force.
#[derive(Clone, Copy)]
pub(super) enum Push {
    Impulse,
    Force,
}

#[derive(Clone)]
pub(super) enum MoreKind {
    Follow {
        route: Arc<Route>,
        /// Adds the path to where the node is, instead of moving the node onto the path.
        from_node: bool,
        turns: bool,
        backwards: bool,
    },
    /// New width and height of a sprite, where given.
    Resize {
        sides: [Option<f64>; 2],
        added: bool,
    },
    ScaleToSize(Size),
    Speed {
        value: f64,
        multiplied: bool,
    },
    Mass {
        value: f64,
        added: bool,
    },
    Move {
        by: Vector,
        at: Option<Point>,
        push: Push,
    },
    Turn {
        by: f64,
        push: Push,
    },
    Send {
        selector: Sel,
        target: Arc<RetainedObject>,
    },
    /// Steers an `SKAudioNode`.
    Sound(SoundKind),
    /// Changes a number of a field or a body.
    Turned {
        dial: Dial,
        value: f64,
        added: bool,
    },
    /// Animates a sprite's `warpGeometry` through one or more `SKWarpGeometryGrid` keyframes.
    Warp {
        warps: Vec<Arc<RetainedObject>>,
        times: Vec<f64>,
        restore: bool,
    },
    /// Solves 2D inverse kinematics along the parent chain up to `root`.
    Reach {
        target: ReachTarget,
        root: Option<Arc<RetainedObject>>,
        velocity: f64,
    },
}

/// What a kind remembers of its node from its first frame on.
#[derive(Clone, Default)]
pub(super) struct Began {
    begun: bool,
    size: Size,
    scale: (f64, f64),
    /// The speed or the mass.
    value: f64,
    /// How much of the path was added to the node so far.
    along: Point,
    /// Initial `warpGeometry` captured and retained when a warp action starts.
    initial_warp: Option<Arc<RetainedObject>>,
}

/// How far an action is: its curved share and time, now and since the frame before.
#[derive(Clone, Copy)]
pub(super) struct Progress {
    pub(super) share: f64,
    pub(super) share_added: f64,
    pub(super) seconds_added: f64,
}

impl Route {
    fn new(path: Id) -> Route {
        let mut points: Vec<(f64, Point)> = Vec::new();
        for point in drawing::path_lines(path).into_iter().flatten() {
            let step = points
                .last()
                .map_or(0.0, |(_, last)| (point.x - last.x).hypot(point.y - last.y));
            if !points.is_empty() && step == 0.0 {
                continue;
            }
            let along = points.last().map_or(0.0, |(before, _)| before + step);
            points.push((along, point));
        }
        Route { points }
    }

    fn length(&self) -> f64 {
        self.points.last().map_or(0.0, |(along, _)| *along)
    }

    /// The place at a share of the length, and the way the path goes there.
    fn at(&self, share: f64) -> (Point, Option<f64>) {
        let along = self.length() * share.clamp(0.0, 1.0);
        let next = self.points.partition_point(|(distance, _)| *distance < along).max(1);
        let (Some(&(start, from)), Some(&(end, to))) = (self.points.get(next - 1), self.points.get(next)) else {
            return (self.points.last().map_or(Point::default(), |(_, point)| *point), None);
        };
        let (across, up) = (to.x - from.x, to.y - from.y);
        if end <= start {
            return (to, None);
        }
        let part = (along - start) / (end - start);
        let place = Point {
            x: from.x + across * part,
            y: from.y + up * part,
        };
        (place, Some(up.atan2(across)))
    }
}

impl MoreKind {
    /// The same action backwards, and how long it takes when `duration` is the time forwards.
    ///
    /// Most have no way back: Apple then waits the same time and changes nothing.
    pub(super) fn reversed(&self, duration: f64) -> (ActionKind, f64) {
        let kind = match self.clone() {
            MoreKind::Follow {
                route,
                from_node,
                turns,
                backwards,
            } => MoreKind::Follow {
                route,
                from_node,
                turns,
                backwards: !backwards,
            },
            MoreKind::Resize { sides, added: true } => MoreKind::Resize {
                sides: sides.map(|side| side.map(|by| -by)),
                added: true,
            },
            MoreKind::Speed {
                value,
                multiplied: true,
            } if value != 0.0 => MoreKind::Speed {
                value: 1.0 / value,
                multiplied: true,
            },
            MoreKind::Mass { value, added: true } => MoreKind::Mass {
                value: -value,
                added: true,
            },
            MoreKind::Move { by, at, push } => MoreKind::Move {
                by: Vector { x: -by.x, y: -by.y },
                at,
                push,
            },
            MoreKind::Turn { by, push } => MoreKind::Turn { by: -by, push },
            MoreKind::Speed { .. } => return (ActionKind::Wait { duration_range: 0.0 }, 0.0),
            MoreKind::Send { .. } => self.clone(),
            MoreKind::Sound(kind) => match kind.reversed() {
                Some(back) => MoreKind::Sound(back),
                None => return (ActionKind::Wait { duration_range: 0.0 }, duration),
            },
            MoreKind::Turned {
                dial,
                value,
                added: true,
            } => MoreKind::Turned {
                dial,
                value: -value,
                added: true,
            },
            MoreKind::Turned { .. }
            | MoreKind::Warp { .. }
            | MoreKind::Reach { .. }
            | MoreKind::Resize { .. }
            | MoreKind::ScaleToSize(_)
            | MoreKind::Mass { .. } => return (ActionKind::Wait { duration_range: 0.0 }, duration),
        };
        (ActionKind::More(kind), duration)
    }

    /// Moves the action on `node` on by one frame.
    pub(super) fn apply(&self, began: &mut Began, node: Id, progress: Progress) {
        if !began.begun {
            *began = self.begin(node);
        }
        let part = |from: f64, to: f64| from + (to - from) * progress.share;
        match self {
            MoreKind::Follow {
                route,
                from_node,
                turns,
                backwards,
            } => follow(began, node, route, (*from_node, *turns, *backwards), progress),
            MoreKind::Resize { sides, added } => {
                let new = |side: Option<f64>, old: f64| match (side, added) {
                    (Some(by), true) => old + by * progress.share,
                    (Some(to), false) => part(old, to),
                    (None, _) => old,
                };
                let (width, height) = (new(sides[0], began.size.width), new(sides[1], began.size.height));
                with_sprite_size(node, |size| *size = Size { width, height });
            }
            MoreKind::ScaleToSize(to) => {
                let scale = |to: f64, size: f64, scale: f64| if size == 0.0 { scale } else { part(scale, to / size) };
                let across = scale(to.width, began.size.width, began.scale.0);
                let up = scale(to.height, began.size.height, began.scale.1);
                with_node(node, |state| (state.x_scale, state.y_scale) = (across, up));
            }
            MoreKind::Speed { value, multiplied } => {
                let to = if *multiplied { began.value * value } else { *value };
                with_node(node, |state| state.speed = part(began.value, to));
            }
            MoreKind::Mass { value, added } => {
                let to = if *added { began.value + value } else { *value };
                change_mass(body_of(node), part(began.value, to));
            }
            MoreKind::Move { by, at, push: kind } => {
                let much = kind.share(progress);
                let by = Vector {
                    x: by.x * much,
                    y: by.y * much,
                };
                push(body_of(node), by, *at);
            }
            MoreKind::Turn { by, push } => turn(body_of(node), by * push.share(progress)),
            MoreKind::Send { selector, target } => {
                let name = runtime::lock().sel_name(*selector);
                runtime::send(target.object(), &name, &[node]);
            }
            MoreKind::Sound(kind) => kind.apply(began.value, node, progress),
            MoreKind::Turned { dial, value, added } => {
                let to = if *added { began.value + value } else { *value };
                dial.write(node, part(began.value, to));
            }
            MoreKind::Warp { warps, times, restore } => {
                let start_warp = began.initial_warp.as_ref().map_or(0, |held| held.object());
                apply_warp(node, start_warp, warps, times, *restore, progress);
            }
            MoreKind::Reach { target, root, velocity } => {
                apply_reach(node, root.as_ref(), target, *velocity, progress);
            }
        }
    }

    fn begin(&self, node: Id) -> Began {
        let initial_warp = match self {
            MoreKind::Warp { .. } => {
                let current = property_get(node, "warpGeometry").unwrap_or(0) as Id;
                (current != 0).then(|| RetainedObject::keep(current))
            }
            _ => None,
        };
        let mut began = Began {
            begun: true,
            initial_warp,
            ..Began::default()
        };
        with_node(node, |state| {
            began.scale = (state.x_scale, state.y_scale);
            began.value = state.speed;
        });
        with_sprite_size(node, |size| began.size = *size);
        if matches!(self, MoreKind::Mass { .. }) {
            began.value = mass_of(body_of(node));
        }
        if let MoreKind::Sound(kind) = self {
            began.value = kind.begin(node);
        }
        if let MoreKind::Turned { dial, .. } = self {
            began.value = dial.read(node);
        }
        began
    }
}

impl Push {
    /// How much of the push this frame gives.
    fn share(self, progress: Progress) -> f64 {
        match self {
            Push::Impulse => progress.share_added,
            Push::Force => progress.seconds_added,
        }
    }
}

fn follow(began: &mut Began, node: Id, route: &Route, ways: (bool, bool, bool), progress: Progress) {
    let (from_node, turns, backwards) = ways;
    let share = if backwards {
        1.0 - progress.share
    } else {
        progress.share
    };
    let (mut place, direction) = route.at(share);
    if from_node && backwards {
        let (end, _) = route.at(1.0);
        place.x -= end.x;
        place.y -= end.y;
    }
    with_node(node, |state| {
        if from_node {
            state.position.x += place.x - began.along.x;
            state.position.y += place.y - began.along.y;
        } else {
            state.position = place;
        }
        // The node's top points the way it goes, once it moves.
        if let Some(direction) = direction.filter(|_| turns && progress.share > 0.0) {
            let forwards = match backwards {
                true if direction > 0.0 => direction - std::f64::consts::PI,
                true => direction + std::f64::consts::PI,
                false => direction,
            };
            state.z_rotation = forwards - FRAC_PI_2;
        }
    });
    began.along = place;
}

fn with_node(node: Id, work: impl FnOnce(&mut super::state::NodeState)) {
    let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        work(state);
    }
}

fn with_sprite_size(node: Id, work: impl FnOnce(&mut Size)) {
    let mut guard = SPRITES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(sprite) = guard.as_mut().and_then(|map| map.get_mut(&node)) {
        work(&mut sprite.size);
    }
}

fn body_of(node: Id) -> Id {
    let mut body = 0;
    with_node(node, |state| body = state.physics_body);
    body
}

// ----- Factory methods -----

/// Adds the factory methods to `SKAction`.
pub(super) fn register() {
    class_methods(
        runtime::class_named("SKAction"),
        &[
            ("followPath:duration:", follow_path as usize),
            ("followPath:speed:", follow_path_speed as usize),
            ("followPath:asOffset:orientToPath:duration:", follow_path_ways as usize),
            (
                "followPath:asOffset:orientToPath:speed:",
                follow_path_ways_speed as usize,
            ),
            ("resizeToWidth:height:duration:", resize_to as usize),
            ("resizeByWidth:height:duration:", resize_by as usize),
            ("resizeToWidth:duration:", resize_to_width as usize),
            ("resizeToHeight:duration:", resize_to_height as usize),
            ("scaleToSize:duration:", scale_to_size as usize),
            ("speedTo:duration:", speed_to as usize),
            ("speedBy:duration:", speed_by as usize),
            ("changeMassTo:duration:", mass_to as usize),
            ("changeMassBy:duration:", mass_by as usize),
            ("applyForce:duration:", force as usize),
            ("applyForce:atPoint:duration:", force_at as usize),
            ("applyImpulse:duration:", impulse as usize),
            ("applyImpulse:atPoint:duration:", impulse_at as usize),
            ("applyTorque:duration:", torque as usize),
            ("applyAngularImpulse:duration:", angular_impulse as usize),
            ("performSelector:onTarget:", perform as usize),
        ],
    );
}

fn make(kind: MoreKind, duration: f64) -> Id {
    make_action(ActionSpec::new(ActionKind::More(kind), duration))
}

/// Follows a path for a time, or at a speed when `duration` is given for its length.
fn make_follow(path: Id, from_node: bool, turns: bool, duration: impl FnOnce(f64) -> f64) -> Id {
    let route = Arc::new(Route::new(path));
    let duration = duration(route.length());
    let kind = MoreKind::Follow {
        route,
        from_node,
        turns,
        backwards: false,
    };
    make(kind, duration)
}

fn at_speed(speed: f64) -> impl FnOnce(f64) -> f64 {
    move |length| if speed > 0.0 { length / speed } else { 0.0 }
}

extern "C" fn follow_path(_: Class, _: Sel, path: Id, duration: f64) -> Id {
    make_follow(path, true, true, |_| duration)
}

extern "C" fn follow_path_speed(_: Class, _: Sel, path: Id, speed: f64) -> Id {
    make_follow(path, true, true, at_speed(speed))
}

extern "C" fn follow_path_ways(_: Class, _: Sel, path: Id, from_node: u8, turns: u8, duration: f64) -> Id {
    make_follow(path, from_node != 0, turns != 0, |_| duration)
}

extern "C" fn follow_path_ways_speed(_: Class, _: Sel, path: Id, from_node: u8, turns: u8, speed: f64) -> Id {
    make_follow(path, from_node != 0, turns != 0, at_speed(speed))
}

fn make_resize(sides: [Option<f64>; 2], added: bool, duration: f64) -> Id {
    make(MoreKind::Resize { sides, added }, duration)
}

extern "C" fn resize_to(_: Class, _: Sel, width: f64, height: f64, duration: f64) -> Id {
    make_resize([Some(width), Some(height)], false, duration)
}

extern "C" fn resize_by(_: Class, _: Sel, width: f64, height: f64, duration: f64) -> Id {
    make_resize([Some(width), Some(height)], true, duration)
}

extern "C" fn resize_to_width(_: Class, _: Sel, width: f64, duration: f64) -> Id {
    make_resize([Some(width), None], false, duration)
}

extern "C" fn resize_to_height(_: Class, _: Sel, height: f64, duration: f64) -> Id {
    make_resize([None, Some(height)], false, duration)
}

extern "C" fn scale_to_size(_: Class, _: Sel, size: Size, duration: f64) -> Id {
    make(MoreKind::ScaleToSize(size), duration)
}

extern "C" fn speed_to(_: Class, _: Sel, value: f64, duration: f64) -> Id {
    let multiplied = false;
    make(MoreKind::Speed { value, multiplied }, duration)
}

extern "C" fn speed_by(_: Class, _: Sel, value: f64, duration: f64) -> Id {
    let multiplied = true;
    make(MoreKind::Speed { value, multiplied }, duration)
}

extern "C" fn mass_to(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    let value = f64::from(value);
    make(MoreKind::Mass { value, added: false }, duration)
}

extern "C" fn mass_by(_: Class, _: Sel, value: f32, duration: f64) -> Id {
    let value = f64::from(value);
    make(MoreKind::Mass { value, added: true }, duration)
}

fn make_push(by: Vector, at: Option<Point>, push: Push, duration: f64) -> Id {
    make(MoreKind::Move { by, at, push }, duration)
}

extern "C" fn force(_: Class, _: Sel, by: Vector, duration: f64) -> Id {
    make_push(by, None, Push::Force, duration)
}

extern "C" fn force_at(_: Class, _: Sel, by: Vector, at: Point, duration: f64) -> Id {
    make_push(by, Some(at), Push::Force, duration)
}

extern "C" fn impulse(_: Class, _: Sel, by: Vector, duration: f64) -> Id {
    make_push(by, None, Push::Impulse, duration)
}

extern "C" fn impulse_at(_: Class, _: Sel, by: Vector, at: Point, duration: f64) -> Id {
    make_push(by, Some(at), Push::Impulse, duration)
}

extern "C" fn torque(_: Class, _: Sel, by: f64, duration: f64) -> Id {
    let push = Push::Force;
    make(MoreKind::Turn { by, push }, duration)
}

extern "C" fn angular_impulse(_: Class, _: Sel, by: f64, duration: f64) -> Id {
    let push = Push::Impulse;
    make(MoreKind::Turn { by, push }, duration)
}

extern "C" fn perform(_: Class, _: Sel, selector: Sel, target: Id) -> Id {
    let target = RetainedObject::keep(target);
    make(MoreKind::Send { selector, target }, 0.0)
}
