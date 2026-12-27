//! Screen elements as solid bodies: what the behaviors of an animator make of them for a frame.
//!
//! Used by `super::{animator, attachments}`. Uses `super::{attachments, behaviors, collisions, forces, traits}`,
//! `crate::apple::graphics::{geometry, sprite_kit}` (whose physics it is) and `crate::apple_objects::runtime`.
//!
//! The physics counts in metres of 150 points, as Apple's does.
//!
//! Main parts, in order: `place_of`, `Thing` (an item between frames), `World` with `gather`, its steps, and `Touch`.

use std::collections::HashMap;
use std::f64::consts::TAU;

use super::attachments::{Attachment, Hold};
use super::behaviors::{Behavior, Kind};
use super::fields::{Field, Pulled};
use super::forces::{Push, Snap};
pub(super) use super::things::{place_of, still_body, Thing};
use super::traits::{self, Traits, USUAL};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::sprite_kit::rigid_bodies::bodies::Body;
use crate::apple::graphics::sprite_kit::rigid_bodies::joints::{Held, Joint, Kind as JointKind};
use crate::apple::graphics::sprite_kit::rigid_bodies::shapes::SKIN;
use crate::apple::graphics::sprite_kit::rigid_bodies::solver::{step, Memory};
use crate::apple::graphics::sprite_kit::rigid_bodies::vectors::cross;
use crate::apple::graphics::sprite_kit::{metres, BodyShape, Vector, PIXELS_PER_METER};
use crate::apple_objects::runtime::Id;

/// How much faster gravity of 1 makes things every second, in points a second.
const GRAVITY: f64 = 1000.0;
/// A push of 1 makes a square of 100 points this much faster every second, or once.
const PUSH: f64 = 100.0;
const SQUARE_AREA: f64 = 100.0 * 100.0;
/// How quickly something snaps into place, in swings a second; and how much it swings at the least.
const SNAP_SWINGS: f64 = 2.5;
const LEAST_SNAP_DAMPING: f64 = 0.2;
/// So many behaviors can keep their collisions apart.
const MOST_COLLISIONS: usize = 16;
/// A field pulling harder than this, in metres a second each second, keeps its items from resting.
const WAKING_PULL: f64 = 0.01;

/// What touches what, for a collision behavior: an item, and another item or the wall with this key and name.
#[derive(Clone, Copy, Debug)]
pub(super) struct Touch {
    pub(super) behavior: Id,
    pub(super) item: Id,
    pub(super) other: Other,
    pub(super) at: Point,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Other {
    Item(Id),
    Wall { key: usize, name: Id },
}

impl Touch {
    pub(super) fn is_same(&self, other: &Touch) -> bool {
        (self.behavior, self.item, self.other) == (other.behavior, other.item, other.other)
    }
}

/// The wall a still body is.
struct Standing {
    behavior: Id,
    name: Id,
}

/// The items of an animator for the length of a frame: first the things, then walls and points to hang from.
pub(super) struct World {
    bodies: Vec<Body>,
    joints: Vec<Joint>,
    /// By body: the walls' behaviors and names.
    walls: HashMap<usize, Standing>,
    /// Which items bump into each other, by behavior.
    meeting: Vec<(Id, Vec<Id>)>,
    /// The bodies that are drawn to a point.
    snaps: Vec<(usize, Snap)>,
    /// How each body is pulled without its fields and snaps.
    pulls: Vec<(Vector, f64)>,
    /// The fields and the bodies each acts on.
    fields: Vec<(Field, Vec<usize>)>,
    /// By body.
    charges: Vec<f64>,
}

/// Makes the world of a frame. `around` is what the reference view shows, for walls at its edges.
pub(super) fn gather(things: &[Thing], behaviors: &[(Id, Behavior)], around: Option<Rect>) -> World {
    let places: HashMap<Id, usize> = things
        .iter()
        .enumerate()
        .map(|(place, thing)| (thing.item, place))
        .collect();
    let mut world = World {
        bodies: things.iter().map(Thing::body).collect(),
        joints: Vec::new(),
        walls: HashMap::new(),
        meeting: Vec::new(),
        snaps: Vec::new(),
        pulls: Vec::new(),
        fields: Vec::new(),
        charges: vec![0.0; things.len()],
    };
    let known = |behavior: &Behavior| -> Vec<usize> {
        behavior
            .items
            .iter()
            .filter_map(|item| places.get(item).copied())
            .collect()
    };
    world.weigh(things, behaviors, &known);
    for (id, behavior) in behaviors {
        let members = known(behavior);
        match &behavior.kind {
            Kind::Plain | Kind::Traits(_) => {}
            Kind::Gravity(way) => {
                let pull = way.vector() * (GRAVITY / PIXELS_PER_METER);
                for member in members {
                    let body = &mut world.bodies[member];
                    if body.inverse_mass > 0.0 {
                        body.pull += pull;
                    }
                }
            }
            Kind::Push(push) if push.is_spent => {}
            Kind::Push(push) => world.push(*id, push, &members),
            Kind::Snap(snap) => world
                .snaps
                .extend(members.first().map(|&member| (member, snap.clone()))),
            Kind::Attachment(attachment) => world.hang(attachment, &members),
            Kind::Field(field) => world.fields.push((field.clone(), members)),
            Kind::Collision(_) => {}
        }
    }
    let collisions = behaviors
        .iter()
        .filter(|(_, behavior)| matches!(behavior.kind, Kind::Collision(_)));
    for (place, (id, behavior)) in collisions.enumerate() {
        world.collide(place, *id, behavior, &known(behavior), around);
    }
    world.pulls = world.bodies.iter().map(|body| (body.pull, body.twist)).collect();
    world
}

impl World {
    /// Gives each item its weight and the like; of behaviors that say the same thing the last wins.
    fn weigh(&mut self, things: &[Thing], behaviors: &[(Id, Behavior)], known: &dyn Fn(&Behavior) -> Vec<usize>) {
        let mut found: Vec<Option<Traits>> = vec![None; things.len()];
        for (_, behavior) in behaviors {
            if let Kind::Traits(traits) = &behavior.kind {
                for member in known(behavior) {
                    found[member].get_or_insert_with(Traits::default).take_over(traits);
                }
            }
        }
        let usual = USUAL;
        for (((thing, traits), body), charge) in things.iter().zip(&found).zip(&mut self.bodies).zip(&mut self.charges)
        {
            let traits = traits.as_ref().unwrap_or(&usual);
            *charge = traits.charge;
            let square_points = thing.shape.weight.area * PIXELS_PER_METER * PIXELS_PER_METER;
            let mass = square_points * traits.density / SQUARE_AREA;
            let inertia = thing.shape.weight.inertia(mass, false);
            body.friction = traits.friction;
            body.bounce = traits.elasticity;
            if traits.is_anchored || mass <= 0.0 {
                (body.velocity, body.spin) = (Vector::default(), 0.0);
                continue;
            }
            body.moves = true;
            body.inverse_mass = 1.0 / mass;
            if traits.turns && inertia > 0.0 {
                body.inverse_inertia = 1.0 / inertia;
            } else {
                body.spin = 0.0;
            }
            body.linear_damping = traits.resistance;
            body.angular_damping = traits.angular_resistance;
        }
        for (id, behavior) in behaviors {
            if !matches!(behavior.kind, Kind::Traits(_)) {
                continue;
            }
            for (item, speed, spin) in traits::take_added(*id) {
                let Some(place) = things.iter().position(|thing| thing.item == item) else {
                    continue;
                };
                let body = &mut self.bodies[place];
                if body.inverse_mass > 0.0 {
                    body.velocity += speed * (1.0 / PIXELS_PER_METER);
                }
                if body.inverse_inertia > 0.0 {
                    body.spin += spin;
                }
                body.wake();
            }
        }
    }

    fn push(&mut self, id: Id, push: &Push, members: &[usize]) {
        // The way's length, in metres a second for a square of 100 points.
        let strength = push.way.vector() * (PUSH / PIXELS_PER_METER);
        for &member in members {
            let body = &mut self.bodies[member];
            let offset = push
                .offsets
                .iter()
                .find(|(item, _)| *item == body.key)
                .map(|(_, offset)| *offset);
            let arm = offset.map_or(Vector::default(), |offset| {
                body.place.turn.apply(metres(offset.x, offset.y) - body.own_middle)
            });
            let (faster, spun) = (
                strength * body.inverse_mass,
                cross(arm, strength) * body.inverse_inertia,
            );
            if push.at_once {
                body.velocity += faster;
                body.spin += spun;
                body.wake();
            } else {
                body.pull += faster;
                body.twist += spun;
            }
        }
        if push.at_once {
            super::behaviors::read(id, |state| {
                if let Kind::Push(push) = &mut state.kind {
                    push.is_spent = true;
                }
            });
        }
    }

    fn hang(&mut self, attachment: &Attachment, members: &[usize]) {
        let (item, other) = match (attachment.to_item, members) {
            (true, &[item, other]) => (item, other),
            (false, &[item]) => {
                let mut point = still_body(
                    attachment.key,
                    &BodyShape::rectangle(
                        Size {
                            width: 0.0,
                            height: 0.0,
                        },
                        attachment.anchor,
                    ),
                );
                point.place.origin = metres(attachment.anchor.x, attachment.anchor.y);
                point.middle = point.place.origin;
                self.bodies.push(point);
                (item, self.bodies.len() - 1)
            }
            // One of its items is gone.
            _ => return,
        };
        let as_metres = |length: f64| length / PIXELS_PER_METER;
        let limits = attachment.range.limits();
        let kind = match attachment.hold {
            Hold::Line if attachment.length <= 0.0 && attachment.frequency <= 0.0 => JointKind::Pin {
                limits: None,
                speed: 0.0,
                strength: attachment.torque,
            },
            Hold::Line => JointKind::Spring {
                length: as_metres(attachment.length),
                frequency: attachment.frequency,
                damping: attachment.damping,
            },
            Hold::Fixed => JointKind::Fixed,
            Hold::Pin => JointKind::Pin {
                limits,
                speed: 0.0,
                strength: attachment.torque,
            },
            Hold::Slide(axis) => {
                let long = axis.x.hypot(axis.y);
                if long.is_nan() || long <= 0.0 {
                    return;
                }
                JointKind::Slider {
                    axis: axis * (1.0 / long),
                    limits: limits.map(|(least, most)| (as_metres(least), as_metres(most))),
                }
            }
            Hold::Rope => JointKind::Rope {
                longest: as_metres(attachment.length),
            },
        };
        let offset = |point: Point| metres(point.x, point.y);
        self.joints.push(Joint {
            key: attachment.key,
            pair: (other, item),
            anchors: (offset(attachment.offsets.1), offset(attachment.offsets.0)),
            angle: attachment.angle,
            kind,
            held: Held::default(),
        });
    }

    fn collide(&mut self, place: usize, id: Id, behavior: &Behavior, members: &[usize], around: Option<Rect>) {
        let Kind::Collision(collision) = &behavior.kind else {
            return;
        };
        let place = place % MOST_COLLISIONS;
        let (item_bit, wall_bit) = (1u32 << (2 * place), 1u32 << (2 * place + 1));
        for &member in members {
            let masks = &mut self.bodies[member].masks;
            if collision.meets_items() {
                masks.category |= item_bit;
                masks.collides |= item_bit;
            }
            if collision.meets_walls() {
                masks.collides |= wall_bit;
            }
            masks.hears = masks.collides;
        }
        if collision.meets_items() {
            self.meeting.push((id, behavior.items.clone()));
        }
        if !collision.meets_walls() {
            return;
        }
        let edges = around.zip(collision.around).map(|(around, inside)| {
            let gap = SKIN * PIXELS_PER_METER;
            let (left, top) = (around.origin.x + inside.left, around.origin.y + inside.top);
            let right = (around.origin.x + around.size.width - inside.right).max(left) + gap;
            let bottom = (around.origin.y + around.size.height - inside.bottom).max(top) + gap;
            let (left, top) = (left - gap, top - gap);
            let corners = [(left, top), (right, top), (right, bottom), (left, bottom), (left, top)];
            (
                collision.around_key,
                0,
                BodyShape::chain(&corners.map(|(x, y)| Point { x, y })),
            )
        });
        let named = collision
            .walls
            .iter()
            .map(|wall| (wall.key, wall.name, wall.shape.clone()));
        for (key, name, shape) in edges.into_iter().chain(named) {
            let mut wall = still_body(key, &shape);
            wall.masks.category = wall_bit;
            self.walls.insert(self.bodies.len(), Standing { behavior: id, name });
            self.bodies.push(wall);
        }
    }

    /// Works out anew what pulls the bodies that fields and snaps act on, which changes as they move.
    fn pull_again(&mut self, small: f64, time: f64) {
        let snapped = self.snaps.iter().map(|(member, _)| member);
        for &member in self.fields.iter().flat_map(|(_, members)| members).chain(snapped) {
            let body = &mut self.bodies[member];
            (body.pull, body.twist) = self.pulls[member];
        }
        for (field, members) in &self.fields {
            for &member in members {
                let body = &mut self.bodies[member];
                if body.inverse_mass <= 0.0 {
                    continue;
                }
                let pulled = Pulled {
                    item: body.key,
                    at: body.place.origin,
                    velocity: body.velocity,
                    mass: 1.0 / body.inverse_mass,
                    charge: self.charges[member],
                    seconds: small,
                };
                let pull = field.pull(&pulled, time);
                if pull.x.hypot(pull.y) > WAKING_PULL {
                    body.wake();
                }
                body.pull += pull;
            }
        }
        self.pull_snaps();
    }

    /// Pulls what snaps towards its point, like a spring, and turns it upright.
    fn pull_snaps(&mut self) {
        for (member, snap) in &self.snaps {
            let body = &mut self.bodies[*member];
            if body.resting {
                continue;
            }
            let quick = TAU * SNAP_SWINGS;
            let slowing = 2.0 * quick * (LEAST_SNAP_DAMPING + (1.0 - LEAST_SNAP_DAMPING) * snap.damping);
            if body.inverse_mass > 0.0 {
                let away = metres(snap.to.x, snap.to.y) - body.place.origin;
                body.pull += away * (quick * quick) - body.velocity * slowing;
            }
            if body.inverse_inertia > 0.0 {
                // The short way round.
                let off = (body.angle + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
                body.twist += -off * quick * quick - body.spin * slowing;
            }
        }
    }

    /// Goes on by `steps` steps of `small` seconds, and tells what touched on the way.
    pub(super) fn go_on(&mut self, memory: &mut Memory, steps: usize, small: f64, time: f64) -> Vec<Touch> {
        let mut found: Vec<Touch> = Vec::new();
        for passed in 0..steps {
            self.pull_again(small, time + passed as f64 * small);
            for touching in step(&mut self.bodies, &mut self.joints, memory, small) {
                if !touching.heard {
                    continue;
                }
                for touch in self.touches_of(touching.pair, touching.at) {
                    if !found.iter().any(|known| known.is_same(&touch)) {
                        found.push(touch);
                    }
                }
            }
            for body in &mut self.bodies {
                body.was_moved = false;
            }
        }
        found
    }

    fn touches_of(&self, pair: (usize, usize), at: Vector) -> Vec<Touch> {
        let at = at * PIXELS_PER_METER;
        let at = Point { x: at.x, y: at.y };
        let pair = (pair.0.min(pair.1), pair.0.max(pair.1));
        let (item, other) = (self.bodies[pair.0].key, self.bodies[pair.1].key);
        if let Some(wall) = self.walls.get(&pair.1) {
            return vec![Touch {
                behavior: wall.behavior,
                item,
                other: Other::Wall {
                    key: other,
                    name: wall.name,
                },
                at,
            }];
        }
        let both = self
            .meeting
            .iter()
            .filter(|(_, items)| items.contains(&item) && items.contains(&other));
        both.map(|&(behavior, _)| Touch {
            behavior,
            item,
            other: Other::Item(other),
            at,
        })
        .collect()
    }

    /// Puts what became of the bodies into the things they were made of.
    pub(super) fn put_back(self, things: &mut [Thing]) {
        for ((thing, body), charge) in things.iter_mut().zip(self.bodies).zip(self.charges) {
            thing.charge = charge;
            if body.inverse_mass > 0.0 {
                thing.mass = 1.0 / body.inverse_mass;
            }
            thing.middle = body.place.origin;
            thing.angle = body.angle;
            thing.has_turned |= body.angle != thing.first_angle;
            thing.velocity = body.velocity;
            thing.spin = body.spin;
            thing.resting = body.resting || !body.moves;
            thing.calm_for = body.calm_for;
            thing.leaned_on = body.touched;
            thing.was_moved = false;
        }
    }
}
