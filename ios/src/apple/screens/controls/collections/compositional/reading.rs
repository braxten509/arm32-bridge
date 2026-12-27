//! The objects of a compositional layout as plain values.
//!
//! Used by `super::{solving, sections, layout, list}`. Uses `graphics::geometry`, `core_data::collections`,
//! `controls::helpers::Insets` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Long`, `Gap`, `Anchor`, `Badge`, `Item` and `Inside`, and reading each.

use super::{ALIKE, COUNT, DOWN, ESTIMATED, EVENLY, FIXED, MEANING, OF_HEIGHT, PROVIDER};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::screens::controls::helpers::Insets;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple_objects::runtime::{self, Id};

/// How long something is in one direction.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Long {
    /// This part of its container's width.
    OfWidth(f64),
    OfHeight(f64),
    Fixed(f64),
    /// As its view would like, and this until that is known.
    Estimated(f64),
    /// As the largest of those beside it would like.
    Alike(f64),
}

impl Long {
    pub(super) fn is_free(self) -> bool {
        matches!(self, Long::Estimated(_) | Long::Alike(_))
    }

    pub(super) fn within(self, room: Size) -> f64 {
        match self {
            Long::OfWidth(part) => whole_pixels(room.width * part),
            Long::OfHeight(part) => whole_pixels(room.height * part),
            Long::Fixed(long) | Long::Estimated(long) | Long::Alike(long) => long,
        }
    }
}

/// Parts of a room are cut to whole pixels.
fn whole_pixels(value: f64) -> f64 {
    const SLACK: f64 = 0.001;
    let scale = screen_points().2.max(1.0);
    (value * scale + SLACK).floor() / scale
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Gap {
    pub(super) least: f64,
    pub(super) grows: bool,
}

/// The space an item keeps around itself.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Around {
    pub(super) leading: Gap,
    pub(super) top: Gap,
    pub(super) trailing: Gap,
    pub(super) bottom: Gap,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) struct Anchor {
    pub(super) edges: usize,
    pub(super) offset: Point,
    /// The offset counts in sizes of the view instead of points.
    pub(super) is_shared: bool,
}

/// A view beside an item, a group or a section.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Badge {
    pub(super) wide: Long,
    pub(super) high: Long,
    pub(super) insets: Insets,
    pub(super) kind: String,
    pub(super) depth: isize,
    pub(super) anchor: Anchor,
    pub(super) own_anchor: Option<Anchor>,
}

/// A head, a foot or a side of a section or of the whole layout.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Boundary {
    pub(super) badge: Badge,
    pub(super) extends: bool,
    pub(super) sticks: bool,
    /// `NSRectAlignment`
    pub(super) alignment: usize,
    pub(super) offset: Point,
}

#[derive(Clone, PartialEq, Debug)]
pub(super) enum Inside {
    /// One cell.
    Cell,
    /// Items one after another, repeated as often as they fit or `count` times.
    Items {
        items: Vec<Item>,
        down: bool,
        count: usize,
        evenly: bool,
        gap: Gap,
    },
    /// Whatever this block says.
    Custom(Id),
}

#[derive(Clone, PartialEq, Debug)]
pub(super) struct Item {
    pub(super) wide: Long,
    pub(super) high: Long,
    pub(super) insets: Insets,
    pub(super) around: Around,
    pub(super) badges: Vec<Badge>,
    pub(super) inside: Inside,
}

// ----- Reading each -----

fn get(object: Id, name: &str) -> Id {
    if object == 0 {
        0
    } else {
        runtime::send(object, name, &[])
    }
}

pub(super) fn list(object: Id, name: &str) -> Vec<Id> {
    match get(object, name) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn long(dimension: Id) -> Long {
    let value: f64 = ask(dimension, "dimension");
    match get(dimension, MEANING) as u64 {
        OF_HEIGHT => Long::OfHeight(value),
        FIXED => Long::Fixed(value),
        ESTIMATED => Long::Estimated(value),
        ALIKE => Long::Alike(value),
        // `NSCollectionLayoutItem`s without a size, such as backgrounds, are as large as what they belong to.
        _ if dimension == 0 => Long::OfWidth(1.0),
        _ => Long::OfWidth(value),
    }
}

fn gap(spacing: Id) -> Gap {
    Gap {
        least: ask(spacing, "spacing"),
        grows: get(spacing, "isFlexibleSpacing") & 0xFF != 0,
    }
}

fn anchor(object: Id) -> Anchor {
    Anchor {
        edges: get(object, "edges"),
        offset: ask(object, "offset"),
        is_shared: get(object, "isFractionalOffset") & 0xFF != 0,
    }
}

fn sizes(object: Id) -> (Long, Long) {
    let size = get(object, "layoutSize");
    let high = match size {
        0 => Long::OfHeight(1.0),
        size => long(get(size, "heightDimension")),
    };
    (long(get(size, "widthDimension")), high)
}

pub(super) fn badge(object: Id) -> Badge {
    let (wide, high) = sizes(object);
    let own = if runtime::responds(object, "itemAnchor") {
        get(object, "itemAnchor")
    } else {
        0
    };
    let kind = get(object, "elementKind");
    Badge {
        wide,
        high,
        insets: ask(object, "contentInsets"),
        kind: if kind == 0 { String::new() } else { string::get(kind) },
        depth: get(object, "zIndex") as isize,
        anchor: match runtime::responds(object, "containerAnchor") {
            true => anchor(get(object, "containerAnchor")),
            false => Anchor::default(),
        },
        own_anchor: (own != 0).then(|| anchor(own)),
    }
}

pub(super) fn boundary(object: Id) -> Boundary {
    let is = |name: &str| get(object, name) & 0xFF != 0;
    Boundary {
        badge: badge(object),
        extends: is("extendsBoundary"),
        sticks: is("pinToVisibleBounds"),
        alignment: get(object, "alignment"),
        offset: ask(object, "offset"),
    }
}

pub(super) fn item(object: Id) -> Item {
    let (wide, high) = sizes(object);
    let around = get(object, "edgeSpacing");
    let side = |name: &str| gap(get(around, name));
    Item {
        wide,
        high,
        insets: ask(object, "contentInsets"),
        around: Around {
            leading: side("leading"),
            top: side("top"),
            trailing: side("trailing"),
            bottom: side("bottom"),
        },
        badges: list(object, "supplementaryItems").into_iter().map(badge).collect(),
        inside: inside(object),
    }
}

fn inside(object: Id) -> Inside {
    if !runtime::is_kind_of(object, runtime::class_named("NSCollectionLayoutGroup")) {
        return Inside::Cell;
    }
    match get(object, PROVIDER) {
        0 => Inside::Items {
            items: list(object, "subitems").into_iter().map(item).collect(),
            down: get(object, DOWN) == 1,
            count: get(object, COUNT),
            evenly: get(object, EVENLY) == 1,
            gap: gap(get(object, "interItemSpacing")),
        },
        provider => Inside::Custom(provider),
    }
}
