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
use super::forces::{Push, Snap};
use super::traits::{self, Traits, USUAL};
use super::{ask, sound, sound_point};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::sprite_kit::rigid_bodies::bodies::{Body, Masks};
use crate::apple::graphics::sprite_kit::rigid_bodies::joints::{Held, Joint, Kind as JointKind};
use crate::apple::graphics::sprite_kit::rigid_bodies::shapes::{Extent, SKIN};
use crate::apple::graphics::sprite_kit::rigid_bodies::solver::{step, Memory};
use crate::apple::graphics::sprite_kit::rigid_bodies::vectors::{cross, Place, Turn};
use crate::apple::graphics::sprite_kit::{metres, solid_of, BodyShape, Vector, PIXELS_PER_METER};
use crate::apple_objects::runtime::{self, Id};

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

/// `UIDynamicItemCollisionBoundsType`.
const BOUNDS_ELLIPSE: usize = 1;
const BOUNDS_PATH: usize = 2;
const ELLIPSE_CORNERS: usize = 24;

/// Where an item is, and how far it is turned.
pub(super) fn place_of(item: Id) -> (Point, f64) {
    let middle = ask::<Point>(item, "center").map_or(Point { x: 0.0, y: 0.0 }, sound_point);
    let turned = ask::<Transform>(item, "transform").unwrap_or(IDENTITY);
    (middle, sound(turned.b.atan2(turned.a)))
}

/// An item between two frames. Places and speeds are in metres.
#[derive(Clone)]
pub(super) struct Thing {
    pub(super) item: Id,
    shape: BodyShape,
    /// Its transform when the animator met it, and how far it was turned.
    first: Transform,
    first_angle: f64,
    middle: Vector,
    angle: f64,
    velocity: Vector,
    spin: f64,
    resting: bool,
    calm_for: f64,
    leaned_on: Vec<usize>,
    was_moved: bool,
    /// Whether it was ever turned since the animator met it.
    has_turned: bool,
}

impl Thing {
    /// Asks an item where it is and what it looks like.
    pub(super) fn of(item: Id) -> Thing {
        let (middle, angle) = place_of(item);
        Thing {
            item,
            shape: shape_of(item),
            first: ask::<Transform>(item, "transform").unwrap_or(IDENTITY),
            first_angle: angle,
            middle: metres(middle.x, middle.y),
            angle,
            velocity: Vector::default(),
            spin: 0.0,
            resting: false,
            calm_for: 0.0,
            leaned_on: Vec::new(),
            was_moved: false,
            has_turned: false,
        }
    }

    /// The game moved it: it is somewhere else now, and as fast as before.
    pub(super) fn moved_to(&mut self, found: Thing) {
        *self = Thing {
            velocity: self.velocity,
            spin: self.spin,
            was_moved: true,
            ..found
        };
    }

    pub(super) fn wake(&mut self) {
        self.resting = false;
        self.calm_for = 0.0;
    }

    pub(super) fn is_awake(&self) -> bool {
        !self.resting
    }

    pub(super) fn center(&self) -> Point {
        let at = self.middle * PIXELS_PER_METER;
        Point { x: at.x, y: at.y }
    }

    /// Its transform now; `None` when it never turned.
    pub(super) fn turned(&self) -> Option<Transform> {
        let by = self.angle - self.first_angle;
        let (sine, cosine) = by.sin_cos();
        let first = self.first;
        self.has_turned.then_some(Transform {
            a: first.a * cosine - first.b * sine,
            b: first.a * sine + first.b * cosine,
            c: first.c * cosine - first.d * sine,
            d: first.c * sine + first.d * cosine,
            ..first
        })
    }

    /// Points and turns a second.
    pub(super) fn speeds(&self) -> (Vector, f64) {
        (self.velocity * PIXELS_PER_METER, self.spin)
    }

    fn body(&self) -> Body {
        let place = Place {
            turn: Turn::by(self.angle),
            origin: self.middle,
        };
        let own_middle = self.shape.weight.middle;
        Body {
            velocity: self.velocity,
            spin: self.spin,
            resting: self.resting,
            calm_for: self.calm_for,
            touched: self.leaned_on.clone(),
            was_moved: self.was_moved,
            own_middle,
            middle: place.apply(own_middle),
            angle: self.angle,
            place,
            ..still_body(self.item, &self.shape)
        }
    }
}

/// An item's shape for bumping; it weighs as much as it looks.
///
/// The physics keeps bodies apart by a skin on each, so the shape is that much smaller: items rest right on things.
fn shape_of(item: Id) -> BodyShape {
    let size = ask::<Rect>(item, "bounds").map_or(
        Size {
            width: 0.0,
            height: 0.0,
        },
        |bounds| bounds.size,
    );
    let kind = ask::<usize>(item, "collisionBoundsType").unwrap_or(0);
    if kind == BOUNDS_PATH {
        let path = runtime::send(item, "collisionBoundingPath", &[]);
        if path != 0 {
            return solid_of(drawing::path_points(runtime::send(path, "CGPath", &[])));
        }
    }
    // Circles have no skin: their edge is where they end.
    let is_round = kind == BOUNDS_ELLIPSE && is_circle(size);
    let smaller = |side: f64| if is_round { side.abs() } else { without_skin(side) };
    let slim = Size {
        width: smaller(size.width),
        height: smaller(size.height),
    };
    BodyShape {
        pieces: outline(kind, slim).pieces,
        weight: outline(kind, size).weight,
    }
}

fn is_circle(size: Size) -> bool {
    (size.width - size.height).abs() < 1.0
}

fn without_skin(side: f64) -> f64 {
    (side.abs() - 2.0 * SKIN * PIXELS_PER_METER).max(side.abs() / 2.0)
}

fn outline(kind: usize, size: Size) -> BodyShape {
    let middle = Point { x: 0.0, y: 0.0 };
    if kind != BOUNDS_ELLIPSE {
        return BodyShape::rectangle(size, middle);
    }
    if is_circle(size) {
        return BodyShape::circle(size.width / 2.0, middle);
    }
    let corners = (0..ELLIPSE_CORNERS).map(|index| {
        let (sine, cosine) = (TAU * index as f64 / ELLIPSE_CORNERS as f64).sin_cos();
        Point {
            x: cosine * size.width / 2.0,
            y: sine * size.height / 2.0,
        }
    });
    solid_of(vec![corners.collect()])
}

/// A body that nothing moves.
fn still_body(key: usize, shape: &BodyShape) -> Body {
    Body {
        key,
        pieces: shape.pieces.clone(),
        masks: Masks {
            category: 0,
            collides: 0,
            hears: 0,
        },
        own_middle: Vector::default(),
        middle: Vector::default(),
        angle: 0.0,
        velocity: Vector::default(),
        spin: 0.0,
        moves: false,
        inverse_mass: 0.0,
        inverse_inertia: 0.0,
        pull: Vector::default(),
        twist: 0.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        friction: USUAL.friction,
        bounce: 0.0,
        precise: false,
        resting: false,
        calm_for: 0.0,
        was_moved: false,
        touched: Vec::new(),
        place: Place {
            turn: Turn::by(0.0),
            origin: Vector::default(),
        },
        corners: Vec::new(),
        extents: Vec::new(),
        extent: Extent::NOTHING,
    }
}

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
    /// How each body is pulled without its snaps.
    pulls: Vec<(Vector, f64)>,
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
        for ((thing, traits), body) in things.iter().zip(&found).zip(&mut self.bodies) {
            let traits = traits.as_ref().unwrap_or(&usual);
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

    /// Pulls what snaps towards its point, like a spring, and turns it upright.
    fn pull_snaps(&mut self) {
        for (member, _) in &self.snaps {
            let body = &mut self.bodies[*member];
            (body.pull, body.twist) = self.pulls[*member];
        }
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
    pub(super) fn go_on(&mut self, memory: &mut Memory, steps: usize, small: f64) -> Vec<Touch> {
        let mut found: Vec<Touch> = Vec::new();
        for _ in 0..steps {
            self.pull_snaps();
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
        for (thing, body) in things.iter_mut().zip(self.bodies) {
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
