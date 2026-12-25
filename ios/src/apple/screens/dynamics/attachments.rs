//! `UIAttachmentBehavior`: an item that hangs from a point or from another item.
//!
//! Used by `super::{behaviors, world}`. Uses `super::{behaviors, collisions, world}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime` and `crate::loader::symbols`.
//!
//! Main parts, in order: `Hold`, `Range` and `Attachment`, `register`, the ways to make one, and its settings.

use super::behaviors::{add_item, change, read, Kind};
use super::collisions::new_key;
use super::world::place_of;
use super::{sound, sound_point, INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::sprite_kit::rigid_bodies::vectors::Turn;
use crate::apple::graphics::sprite_kit::Vector;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

/// `UIAttachmentBehaviorType`.
const TYPE_ITEMS: isize = 0;
const TYPE_ANCHOR: isize = 1;

const NOWHERE: Point = Point { x: 0.0, y: 0.0 };

/// How an attachment holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Hold {
    /// Both points stay as far apart as `length` says: a rod, or a spring with a frequency.
    Line,
    /// As if both were one.
    Fixed,
    /// Both turn about the point.
    Pin,
    /// The item slides along this direction, without turning.
    Slide(Vector),
    /// Both points are no farther apart than `length`.
    Rope,
}

/// `UIFloatRange`: the least and the most.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Range {
    least: f64,
    most: f64,
}

const NO_LIMITS: Range = Range {
    least: f64::NEG_INFINITY,
    most: f64::INFINITY,
};

impl Range {
    /// The limits, unless there are none.
    pub(super) fn limits(self) -> Option<(f64, f64)> {
        const FARTHEST: f64 = 1e9;
        let known = !self.least.is_nan() && !self.most.is_nan() && self.least <= self.most;
        (known && self != NO_LIMITS).then(|| (self.least.max(-FARTHEST), self.most.min(FARTHEST)))
    }
}

/// An attachment of its behavior's first item to the second, or to a point.
#[derive(Clone)]
pub(super) struct Attachment {
    pub(super) key: usize,
    pub(super) hold: Hold,
    pub(super) to_item: bool,
    /// Where it hangs from when it doesn't hang from an item.
    pub(super) anchor: Point,
    /// The points it holds, from the middle of each item as that is turned.
    pub(super) offsets: (Point, Point),
    /// How much farther the item was turned than the other when they were put together.
    pub(super) angle: f64,
    pub(super) length: f64,
    pub(super) frequency: f64,
    pub(super) damping: f64,
    pub(super) torque: f64,
    pub(super) range: Range,
}

impl Default for Attachment {
    fn default() -> Attachment {
        Attachment {
            key: new_key(),
            hold: Hold::Line,
            to_item: false,
            anchor: NOWHERE,
            offsets: (NOWHERE, NOWHERE),
            angle: 0.0,
            length: 0.0,
            frequency: 0.0,
            damping: 0.0,
            torque: 0.0,
            range: NO_LIMITS,
        }
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.data("UIFloatRangeInfinite", leak([f64::NEG_INFINITY, f64::INFINITY]));
    registry.data("UIFloatRangeZero", leak([0.0f64; 2]));
    let class = define_class("UIAttachmentBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithItem:attachedToAnchor:", init_to_anchor as usize),
            (
                "initWithItem:offsetFromCenter:attachedToAnchor:",
                init_offset_to_anchor as usize,
            ),
            ("initWithItem:attachedToItem:", init_to_item as usize),
            (
                "initWithItem:offsetFromCenter:attachedToItem:offsetFromCenter:",
                init_offset_to_item as usize,
            ),
            // The name of iOS 7's first version.
            ("initWithItem:point:attachedToAnchor:", init_offset_to_anchor as usize),
            ("items", super::behaviors::items as usize),
            ("attachedBehaviorType", kind as usize),
            ("anchorPoint", anchor as usize),
            ("setAnchorPoint:", set_anchor as usize),
            ("length", length as usize),
            ("setLength:", set_length as usize),
            ("damping", damping as usize),
            ("setDamping:", set_damping as usize),
            ("frequency", frequency as usize),
            ("setFrequency:", set_frequency as usize),
            ("frictionTorque", torque as usize),
            ("setFrictionTorque:", set_torque as usize),
            ("attachmentRange", range as usize),
            ("setAttachmentRange:", set_range as usize),
        ],
    );
    class_methods(
        class,
        &[
            (
                "slidingAttachmentWithItem:attachedToItem:attachmentAnchor:axisOfTranslation:",
                sliding_to_item as usize,
            ),
            (
                "slidingAttachmentWithItem:attachmentAnchor:axisOfTranslation:",
                sliding as usize,
            ),
            (
                "limitAttachmentWithItem:offsetFromCenter:attachedToItem:offsetFromCenter:",
                rope as usize,
            ),
            (
                "fixedAttachmentWithItem:attachedToItem:attachmentAnchor:",
                fixed as usize,
            ),
            (
                "pinAttachmentWithItem:attachedToItem:attachmentAnchor:",
                pinned as usize,
            ),
        ],
    );
}

// ----- Making one -----

/// Where the point `offset` from an item's middle is on the screen.
fn point_on(item: Id, offset: Point) -> Point {
    let (middle, angle) = place_of(item);
    let (sine, cosine) = angle.sin_cos();
    Point {
        x: middle.x + offset.x * cosine - offset.y * sine,
        y: middle.y + offset.x * sine + offset.y * cosine,
    }
}

/// The opposite: how far from an item's middle a point is, as the item is turned.
fn offset_on(item: Id, point: Point) -> Point {
    let (middle, angle) = place_of(item);
    let (sine, cosine) = angle.sin_cos();
    let (x, y) = (point.x - middle.x, point.y - middle.y);
    Point {
        x: x * cosine + y * sine,
        y: y * cosine - x * sine,
    }
}

fn start(this: Id, items: &[Id], attachment: Attachment) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this != 0 {
        for &item in items {
            add_item(this, item);
        }
        read(this, |state| state.kind = Kind::Attachment(attachment));
    }
    this
}

fn apart(one: Point, other: Point) -> f64 {
    (one.x - other.x).hypot(one.y - other.y)
}

extern "C" fn init_offset_to_anchor(this: Id, _: Sel, item: Id, offset: Point, anchor: Point) -> Id {
    let (offset, anchor) = (sound_point(offset), sound_point(anchor));
    let attachment = Attachment {
        anchor,
        offsets: (offset, NOWHERE),
        length: apart(point_on(item, offset), anchor),
        ..Attachment::default()
    };
    start(this, &[item], attachment)
}

extern "C" fn init_to_anchor(this: Id, selector: Sel, item: Id, anchor: Point) -> Id {
    init_offset_to_anchor(this, selector, item, NOWHERE, anchor)
}

fn between(item: Id, offset: Point, other: Id, other_offset: Point) -> Attachment {
    let offsets = (sound_point(offset), sound_point(other_offset));
    Attachment {
        to_item: true,
        offsets,
        angle: place_of(item).1 - place_of(other).1,
        length: apart(point_on(item, offsets.0), point_on(other, offsets.1)),
        ..Attachment::default()
    }
}

extern "C" fn init_offset_to_item(this: Id, _: Sel, item: Id, offset: Point, other: Id, other_offset: Point) -> Id {
    start(this, &[item, other], between(item, offset, other, other_offset))
}

extern "C" fn init_to_item(this: Id, selector: Sel, item: Id, other: Id) -> Id {
    init_offset_to_item(this, selector, item, NOWHERE, other, NOWHERE)
}

fn made(class: Class, items: &[Id], attachment: Attachment) -> Id {
    let made = start(runtime::send(class, "alloc", &[]), items, attachment);
    runtime::send(made, "autorelease", &[])
}

/// Two items held at the point `anchor` of the screen.
fn held_at(class: Class, (item, other): (Id, Id), anchor: Point, hold: Hold) -> Id {
    let anchor = sound_point(anchor);
    let attachment = Attachment {
        hold,
        anchor,
        ..between(item, offset_on(item, anchor), other, offset_on(other, anchor))
    };
    made(class, &[item, other], attachment)
}

extern "C" fn sliding_to_item(class: Class, _: Sel, item: Id, other: Id, anchor: Point, axis: Vector) -> Id {
    // The direction is the screen's now, and turns with the other item from here on.
    let axis = Turn::by(place_of(other).1).undo(axis);
    held_at(class, (item, other), anchor, Hold::Slide(axis))
}

extern "C" fn sliding(class: Class, _: Sel, item: Id, anchor: Point, axis: Vector) -> Id {
    let anchor = sound_point(anchor);
    let attachment = Attachment {
        hold: Hold::Slide(axis),
        anchor,
        offsets: (offset_on(item, anchor), NOWHERE),
        angle: place_of(item).1,
        ..Attachment::default()
    };
    made(class, &[item], attachment)
}

extern "C" fn rope(class: Class, _: Sel, item: Id, offset: Point, other: Id, other_offset: Point) -> Id {
    let attachment = Attachment {
        hold: Hold::Rope,
        ..between(item, offset, other, other_offset)
    };
    made(class, &[item, other], attachment)
}

extern "C" fn fixed(class: Class, _: Sel, item: Id, other: Id, anchor: Point) -> Id {
    held_at(class, (item, other), anchor, Hold::Fixed)
}

extern "C" fn pinned(class: Class, _: Sel, item: Id, other: Id, anchor: Point) -> Id {
    held_at(class, (item, other), anchor, Hold::Pin)
}

// ----- Settings -----

fn attachment_of(this: Id) -> Attachment {
    read(this, |state| match &state.kind {
        Kind::Attachment(attachment) => attachment.clone(),
        _ => Attachment::default(),
    })
}

fn change_attachment(this: Id, action: impl FnOnce(&mut Attachment)) {
    change(this, |state| {
        if let Kind::Attachment(attachment) = &mut state.kind {
            action(attachment);
        }
    });
}

macro_rules! attachment_number {
    ($get:ident, $set:ident, $field:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            attachment_of(this).$field
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            change_attachment(this, |attachment| attachment.$field = sound(value).max(0.0));
        }
    };
}

attachment_number!(length, set_length, length);
attachment_number!(damping, set_damping, damping);
attachment_number!(frequency, set_frequency, frequency);
attachment_number!(torque, set_torque, torque);

extern "C" fn kind(this: Id, _: Sel) -> isize {
    if attachment_of(this).to_item {
        TYPE_ITEMS
    } else {
        TYPE_ANCHOR
    }
}

extern "C" fn anchor(this: Id, _: Sel) -> Point {
    attachment_of(this).anchor
}

extern "C" fn set_anchor(this: Id, _: Sel, value: Point) {
    change_attachment(this, |attachment| attachment.anchor = sound_point(value));
}

extern "C" fn range(this: Id, _: Sel) -> Range {
    attachment_of(this).range
}

extern "C" fn set_range(this: Id, _: Sel, value: Range) {
    change_attachment(this, |attachment| attachment.range = value);
}
