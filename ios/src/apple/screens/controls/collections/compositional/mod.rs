//! `UICollectionViewCompositionalLayout` and the objects it is put together from: sizes, items, groups and sections.
//!
//! Used by `super::{register, layout, flow, showing}`. Uses `controls::helpers`, `shared::described` and
//! `apple_objects::runtime`.
//!
//! The objects only keep what a game says. `reading` turns them into plain values, `solving` fits items into a
//! group, `sections` puts groups under each other, and `list` makes the sections of a list.
//!
//! Main parts, in order: the tables, `register`, sizes and spaces, items and groups, and views beside items.

mod layout;
mod list;
mod list_parts;
mod reading;
mod sections;
mod sideways;
mod solving;

pub(super) use layout::{forget, is_ours, move_sizes, own_decoration, showed};
pub(super) use list_parts::{row_place, swipe_provider, text_moved};
pub(in crate::apple::screens::controls) use list_parts::{RowLook, RowPlace};
pub(super) use sideways::{arrange, forget_view, room_for, Room};

use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::insets_property;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

// How a dimension is meant.
const OF_WIDTH: u64 = 0;
const OF_HEIGHT: u64 = 1;
const FIXED: u64 = 2;
const ESTIMATED: u64 = 3;
const ALIKE: u64 = 4;
const MEANING: &str = "dimensionMeaning";
/// Where a group runs downwards.
const DOWN: &str = "groupRunsDown";
/// How many items a group has in any case; 0 for as many as fit.
const COUNT: &str = "groupCount";
/// Whether those share the group evenly, as older programs ask for.
const EVENLY: &str = "groupSharesEvenly";
const PROVIDER: &str = "groupItemProvider";

const SMALL: &[Described] = &[
    Described {
        name: "NSCollectionLayoutDimension",
        properties: &[("dimension", Real(0.0)), (MEANING, Whole(0))],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutSize",
        properties: &[("widthDimension", Strong), ("heightDimension", Strong)],
        of_class: &[(
            "sizeWithWidthDimension:heightDimension:",
            Make(&["widthDimension", "heightDimension"]),
        )],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutSpacing",
        properties: &[("spacing", Real(0.0)), ("flexibleSpacing", Flag(false))],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutEdgeSpacing",
        properties: &[
            ("leading", Strong),
            ("top", Strong),
            ("trailing", Strong),
            ("bottom", Strong),
        ],
        of_class: &[(
            "spacingForLeading:top:trailing:bottom:",
            Make(&["leading", "top", "trailing", "bottom"]),
        )],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutAnchor",
        properties: &[
            ("edges", Whole(0)),
            ("offset", Pair("offset.y")),
            ("absoluteOffset", Flag(false)),
            ("fractionalOffset", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutGroupCustomItem",
        properties: &[
            ("frameOrigin", Pair("frameOrigin.y")),
            ("frameSize", Pair("frameSize.h")),
            ("zIndex", Whole(0)),
        ],
        ..BARE
    },
];

const ITEMS: &[Described] = &[
    Described {
        name: "NSCollectionLayoutItem",
        properties: &[
            ("contentInsets", Whole(0)),
            ("edgeSpacing", Copied),
            ("layoutSize", Strong),
            ("supplementaryItems", Copied),
        ],
        of_class: &[
            ("itemWithLayoutSize:", Make(&["layoutSize"])),
            (
                "itemWithLayoutSize:supplementaryItems:",
                Make(&["layoutSize", "supplementaryItems"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutGroup",
        parent: "NSCollectionLayoutItem",
        properties: &[
            ("interItemSpacing", Copied),
            ("subitems", Copied),
            (DOWN, Whole(0)),
            (COUNT, Whole(0)),
            (EVENLY, Whole(0)),
            (PROVIDER, Copied),
        ],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutSupplementaryItem",
        parent: "NSCollectionLayoutItem",
        properties: &[
            ("zIndex", Whole(1)),
            ("elementKind", Copied),
            ("containerAnchor", Strong),
            ("itemAnchor", Strong),
        ],
        of_class: &[
            (
                "supplementaryItemWithLayoutSize:elementKind:containerAnchor:",
                Make(&["layoutSize", "elementKind", "containerAnchor"]),
            ),
            (
                "supplementaryItemWithLayoutSize:elementKind:containerAnchor:itemAnchor:",
                Make(&["layoutSize", "elementKind", "containerAnchor", "itemAnchor"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutBoundarySupplementaryItem",
        parent: "NSCollectionLayoutSupplementaryItem",
        properties: &[
            ("extendsBoundary", Flag(true)),
            ("pinToVisibleBounds", Flag(false)),
            ("alignment", Whole(0)),
            ("offset", Pair("offset.y")),
        ],
        of_class: &[(
            "boundarySupplementaryItemWithLayoutSize:elementKind:alignment:",
            Make(&["layoutSize", "elementKind", "alignment"]),
        )],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutDecorationItem",
        parent: "NSCollectionLayoutItem",
        properties: &[("zIndex", Whole(0)), ("elementKind", Copied)],
        of_class: &[("backgroundDecorationItemWithElementKind:", Make(&["elementKind"]))],
        ..BARE
    },
];

pub(super) fn register(registry: &mut Registry) {
    describe(SMALL);
    describe(ITEMS);
    let of_class: [(&str, &str, usize); 16] = [
        ("Dimension", "fractionalWidthDimension:", of_width as usize),
        ("Dimension", "fractionalHeightDimension:", of_height as usize),
        ("Dimension", "absoluteDimension:", fixed as usize),
        ("Dimension", "estimatedDimension:", estimated as usize),
        ("Dimension", "uniformAcrossSiblingsWithEstimate:", alike as usize),
        ("Spacing", "flexibleSpacing:", flexible_space as usize),
        ("Spacing", "fixedSpacing:", fixed_space as usize),
        ("Anchor", "layoutAnchorWithEdges:", anchor as usize),
        ("Anchor", "layoutAnchorWithEdges:absoluteOffset:", anchor_moved as usize),
        (
            "Anchor",
            "layoutAnchorWithEdges:fractionalOffset:",
            anchor_shared as usize,
        ),
        ("GroupCustomItem", "customItemWithFrame:", custom_item as usize),
        (
            "GroupCustomItem",
            "customItemWithFrame:zIndex:",
            custom_item_at as usize,
        ),
        ("Group", "horizontalGroupWithLayoutSize:subitems:", across as usize),
        ("Group", "verticalGroupWithLayoutSize:subitems:", down as usize),
        (
            "Group",
            "customGroupWithLayoutSize:itemProvider:",
            custom_group as usize,
        ),
        (
            "BoundarySupplementaryItem",
            "boundarySupplementaryItemWithLayoutSize:elementKind:alignment:absoluteOffset:",
            boundary_moved as usize,
        ),
    ];
    for (class, message, function) in of_class {
        let class = runtime::class_named(&format!("NSCollectionLayout{class}"));
        class_methods(class, &[(message, function)]);
    }
    for (message, function) in [
        ("horizontalGroupWithLayoutSize:subitem:count:", across_evenly as usize),
        ("verticalGroupWithLayoutSize:subitem:count:", down_evenly as usize),
        (
            "horizontalGroupWithLayoutSize:repeatingSubitem:count:",
            across_repeated as usize,
        ),
        (
            "verticalGroupWithLayoutSize:repeatingSubitem:count:",
            down_repeated as usize,
        ),
    ] {
        class_methods(runtime::class_named("NSCollectionLayoutGroup"), &[(message, function)]);
    }
    methods(
        runtime::class_named("NSCollectionLayoutDimension"),
        &[
            ("isFractionalWidth", is_of_width as usize),
            ("isFractionalHeight", is_of_height as usize),
            ("isAbsolute", is_fixed as usize),
            ("isEstimated", is_estimated as usize),
            ("isUniformAcrossSiblings", is_alike as usize),
        ],
    );
    methods(
        runtime::class_named("NSCollectionLayoutSpacing"),
        &[("isFixedSpacing", is_fixed_space as usize)],
    );
    methods(
        runtime::class_named("NSCollectionLayoutItem"),
        &[
            ("contentInsets", content_insets as usize),
            ("setContentInsets:", set_content_insets as usize),
        ],
    );
    methods(
        runtime::class_named("NSCollectionLayoutGroupCustomItem"),
        &[("frame", custom_frame as usize)],
    );
    methods(
        runtime::class_named("NSCollectionLayoutGroup"),
        &[("visualDescription", visual_description as usize)],
    );
    sections::register();
    sideways::register();
    layout::register();
    list::register(registry);
}

insets_property!(content_insets, set_content_insets, "contentInsets");

fn made(class: Class) -> Id {
    counted::autorelease(runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

// ----- Sizes and spaces -----

fn dimension(class: Class, value: f64, meaning: u64) -> Id {
    let made = made(class);
    property_set(made, "dimension", value.to_bits());
    property_set(made, MEANING, meaning);
    made
}

extern "C" fn of_width(class: Class, _: Sel, value: f64) -> Id {
    dimension(class, value, OF_WIDTH)
}

extern "C" fn of_height(class: Class, _: Sel, value: f64) -> Id {
    dimension(class, value, OF_HEIGHT)
}

extern "C" fn fixed(class: Class, _: Sel, value: f64) -> Id {
    dimension(class, value, FIXED)
}

extern "C" fn estimated(class: Class, _: Sel, value: f64) -> Id {
    dimension(class, value, ESTIMATED)
}

extern "C" fn alike(class: Class, _: Sel, value: f64) -> Id {
    dimension(class, value, ALIKE)
}

fn means(this: Id, meaning: u64) -> bool {
    runtime::send(this, MEANING, &[]) as u64 == meaning
}

extern "C" fn is_of_width(this: Id, _: Sel) -> bool {
    means(this, OF_WIDTH)
}

extern "C" fn is_of_height(this: Id, _: Sel) -> bool {
    means(this, OF_HEIGHT)
}

extern "C" fn is_fixed(this: Id, _: Sel) -> bool {
    means(this, FIXED)
}

extern "C" fn is_estimated(this: Id, _: Sel) -> bool {
    means(this, ESTIMATED)
}

extern "C" fn is_alike(this: Id, _: Sel) -> bool {
    means(this, ALIKE)
}

fn space(class: Class, value: f64, is_flexible: bool) -> Id {
    let made = made(class);
    property_set(made, "spacing", value.to_bits());
    property_set(made, "flexibleSpacing", is_flexible.into());
    made
}

extern "C" fn flexible_space(class: Class, _: Sel, value: f64) -> Id {
    space(class, value, true)
}

extern "C" fn fixed_space(class: Class, _: Sel, value: f64) -> Id {
    space(class, value, false)
}

extern "C" fn is_fixed_space(this: Id, _: Sel) -> bool {
    runtime::send(this, "isFlexibleSpacing", &[]) & 0xFF == 0
}

fn put_offset(object: Id, offset: Point) {
    property_set(object, "offset", offset.x.to_bits());
    property_set(object, "offset.y", offset.y.to_bits());
}

extern "C" fn anchor(class: Class, _: Sel, edges: usize) -> Id {
    let made = made(class);
    property_set(made, "edges", edges as u64);
    made
}

extern "C" fn anchor_moved(class: Class, _: Sel, edges: usize, offset: Point) -> Id {
    let made = anchor(class, 0, edges);
    put_offset(made, offset);
    property_set(made, "absoluteOffset", 1);
    made
}

extern "C" fn anchor_shared(class: Class, _: Sel, edges: usize, offset: Point) -> Id {
    let made = anchor(class, 0, edges);
    put_offset(made, offset);
    property_set(made, "fractionalOffset", 1);
    made
}

// ----- Items and groups -----

extern "C" fn custom_item(class: Class, _: Sel, frame: Rect) -> Id {
    custom_item_at(class, 0, frame, 0)
}

extern "C" fn custom_item_at(class: Class, _: Sel, frame: Rect, depth: isize) -> Id {
    let made = made(class);
    for (key, value) in [
        ("frameOrigin", frame.origin.x),
        ("frameOrigin.y", frame.origin.y),
        ("frameSize", frame.size.width),
        ("frameSize.h", frame.size.height),
    ] {
        property_set(made, key, value.to_bits());
    }
    property_set(made, "zIndex", depth as u64);
    made
}

extern "C" fn custom_frame(this: Id, _: Sel) -> Rect {
    use crate::apple::shared::asking::ask;
    Rect {
        origin: ask(this, "frameOrigin"),
        size: ask(this, "frameSize"),
    }
}

fn group(class: Class, size: Id, subitems: Id, runs_down: bool) -> Id {
    let made = made(class);
    property_set_object(made, "layoutSize", size);
    let copy = runtime::send(subitems, "copy", &[]);
    property_set_object(made, "subitems", copy);
    counted::release(copy);
    property_set(made, DOWN, runs_down.into());
    made
}

extern "C" fn across(class: Class, _: Sel, size: Id, subitems: Id) -> Id {
    group(class, size, subitems, false)
}

extern "C" fn down(class: Class, _: Sel, size: Id, subitems: Id) -> Id {
    group(class, size, subitems, true)
}

/// A group of `count` times the same item.
fn repeated(class: Class, size: Id, item: Id, count: usize, way: (bool, bool)) -> Id {
    let (runs_down, evenly) = way;
    let list = crate::apple::core_data::collections::array_autoreleased(&[item]);
    let made = group(class, size, list, runs_down);
    property_set(made, COUNT, count as u64);
    property_set(made, EVENLY, evenly.into());
    made
}

extern "C" fn across_evenly(class: Class, _: Sel, size: Id, item: Id, count: usize) -> Id {
    repeated(class, size, item, count, (false, true))
}

extern "C" fn down_evenly(class: Class, _: Sel, size: Id, item: Id, count: usize) -> Id {
    repeated(class, size, item, count, (true, true))
}

extern "C" fn across_repeated(class: Class, _: Sel, size: Id, item: Id, count: usize) -> Id {
    repeated(class, size, item, count, (false, false))
}

extern "C" fn down_repeated(class: Class, _: Sel, size: Id, item: Id, count: usize) -> Id {
    repeated(class, size, item, count, (true, false))
}

extern "C" fn custom_group(class: Class, _: Sel, size: Id, provider: usize) -> Id {
    let made = made(class);
    property_set_object(made, "layoutSize", size);
    let copy = crate::apple_system::mach::block_copy(provider as *mut _);
    property_set_object(made, PROVIDER, copy as Id);
    crate::apple_system::mach::block_release(copy);
    made
}

/// A text for a programmer: which items the group has.
extern "C" fn visual_description(this: Id, _: Sel) -> Id {
    let subitems = runtime::send(this, "subitems", &[]);
    match subitems {
        0 => runtime::send(this, "description", &[]),
        subitems => runtime::send(subitems, "description", &[]),
    }
}

// ----- Views beside items -----

extern "C" fn boundary_moved(class: Class, _: Sel, size: Id, kind: Id, alignment: usize, offset: Point) -> Id {
    let message = "boundarySupplementaryItemWithLayoutSize:elementKind:alignment:";
    let made = runtime::send(class, message, &[size, kind, alignment]);
    put_offset(made, offset);
    made
}
