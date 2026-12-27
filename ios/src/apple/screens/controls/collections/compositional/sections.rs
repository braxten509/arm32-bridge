//! `NSCollectionLayoutSection`: groups one after another, with heads, feet and a background.
//!
//! Used by `super::{register, layout, list, sideways}`. Uses `super::{reading, solving, list_parts}`, `super::super`'s
//! `Element`, `controls::helpers`, `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: the table and `register`, `Plan`, `Spot` and `Laid`, laying a section, its groups, views at
//! its edges, and its background.

use super::list_parts::Rows;
use super::reading::{badge, boundary, item, list, Boundary, Item};
use super::solving::{badge_size, inset_by, solve, Block, Supply};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::collections::{Category, Element};
use crate::apple::screens::controls::helpers::{insets_property, Insets};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Make, Part};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id};

/// `UIContentInsetsReference`: nothing but the section's own insets.
const NO_REFERENCE: usize = 1;
// `NSRectAlignment`
const TOP: usize = 1;
const TOP_LEADING: usize = 2;
const LEADING: usize = 3;
const BOTTOM_LEADING: usize = 4;
const BOTTOM: usize = 5;
const BOTTOM_TRAILING: usize = 6;
const TRAILING: usize = 7;
const TOP_TRAILING: usize = 8;

const SECTION: &[Described] = &[
    Described {
        name: "UICollectionLayoutSectionOrthogonalScrollingProperties",
        properties: &[("decelerationRate", Real(0.0)), ("bounce", Whole(0))],
        ..BARE
    },
    Described {
        name: "NSCollectionLayoutSection",
        properties: &[
            ("group", Copied),
            ("contentInsets", Whole(0)),
            ("interGroupSpacing", Real(0.0)),
            ("contentInsetsReference", Whole(0)),
            ("supplementaryContentInsetsReference", Whole(0)),
            ("supplementariesFollowContentInsets", Flag(true)),
            ("orthogonalScrollingBehavior", Whole(0)),
            ("boundarySupplementaryItems", Copied),
            ("visibleItemsInvalidationHandler", Copied),
            ("decorationItems", Copied),
            (super::list::SETTINGS, Strong),
        ],
        of_class: &[("sectionWithGroup:", Make(&["group"]))],
        of_object: &[(
            "orthogonalScrollingProperties",
            Part("UICollectionLayoutSectionOrthogonalScrollingProperties"),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(SECTION);
    methods(
        runtime::class_named("NSCollectionLayoutSection"),
        &[
            ("contentInsets", content_insets as usize),
            ("setContentInsets:", set_content_insets as usize),
        ],
    );
}

insets_property!(content_insets, set_content_insets, "contentInsets");

/// A section as a game describes it.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Plan {
    /// The section object, held.
    pub(super) object: Id,
    pub(super) group: Item,
    pub(super) insets: Insets,
    pub(super) gap: f64,
    pub(super) boundaries: Vec<Boundary>,
    pub(super) boundaries_follow: bool,
    pub(super) backgrounds: Vec<(String, Insets, isize)>,
    /// How groups scroll across the layout's own direction; 0 if they do not.
    pub(super) sideways: usize,
    pub(super) rows: Option<Rows>,
}

impl Plan {
    pub(super) fn read(object: Id) -> Self {
        let follows = runtime::send(object, "supplementariesFollowContentInsets", &[]) & 0xFF != 0;
        let reference = runtime::send(object, "supplementaryContentInsetsReference", &[]);
        let backgrounds = list(object, "decorationItems").into_iter().map(|background| {
            let read = badge(background);
            (read.kind, read.insets, read.depth)
        });
        Plan {
            object: counted::retain(object),
            group: item(runtime::send(object, "group", &[])),
            insets: ask(object, "contentInsets"),
            gap: ask(object, "interGroupSpacing"),
            boundaries: list(object, "boundarySupplementaryItems")
                .into_iter()
                .map(boundary)
                .collect(),
            boundaries_follow: follows && reference != NO_REFERENCE,
            backgrounds: backgrounds.collect(),
            sideways: runtime::send(object, "orthogonalScrollingBehavior", &[]),
            rows: Rows::read(runtime::send(object, super::list::SETTINGS, &[])),
        }
    }
}

/// One element at its place.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Spot {
    pub(super) element: Element,
    pub(super) frame: Rect,
    pub(super) depth: isize,
    pub(super) free: (bool, bool),
    pub(super) hidden: bool,
    /// Whether it follows the scroll, at the beginning (false) or the end (true) of what shows.
    pub(super) sticks: Option<bool>,
    /// Whether it lies in the part of its section that scrolls by itself.
    pub(super) inner: bool,
}

/// The part of a section that scrolls by itself.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Inner {
    pub(super) frame: Rect,
    pub(super) content: Size,
    pub(super) insets: Insets,
    /// Where each group begins and how long it is.
    pub(super) stops: Vec<(f64, f64)>,
}

/// A section worked out.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Laid {
    /// Where it begins and ends in the direction of scrolling.
    pub(super) start: f64,
    pub(super) end: f64,
    pub(super) spots: Vec<Spot>,
    pub(super) inner: Option<Inner>,
}

/// What a section is laid into.
#[derive(Clone, Copy)]
pub(super) struct Room<'asked> {
    pub(super) section: usize,
    pub(super) count: usize,
    pub(super) is_last: bool,
    pub(super) start: f64,
    /// The size of the view.
    pub(super) view: Size,
    /// What bars and rounded corners take at each edge.
    pub(super) safe: Insets,
    pub(super) runs_down: bool,
    /// The size the view of an element chose.
    pub(super) chosen: &'asked dyn Fn(&Element) -> Option<Size>,
    pub(super) custom: &'asked dyn Fn(Id, Size) -> Vec<(Rect, isize)>,
}

impl Room<'_> {
    /// A corner so far along the scroll and across it.
    fn corner(&self, along: f64, across: f64) -> Point {
        match self.runs_down {
            true => Point { x: across, y: along },
            false => Point { x: along, y: across },
        }
    }

    fn along(&self, size: Size) -> f64 {
        if self.runs_down {
            size.height
        } else {
            size.width
        }
    }
}

// ----- Laying a section -----

/// How much heads and sides take at each edge of what they belong to.
pub(super) fn taken_by(
    edges: Vec<(&Boundary, Element)>,
    container: Size,
    runs_down: bool,
    chosen: &dyn Fn(&Element) -> Option<Size>,
) -> Insets {
    let mut taken = Insets::default();
    for (boundary, element) in edges {
        if !boundary.extends {
            continue;
        }
        let size = badge_size(&boundary.badge, container, chosen(&element));
        let offset = boundary.offset;
        match boundary.alignment {
            TOP | TOP_LEADING | TOP_TRAILING if runs_down => taken.top = taken.top.max(size.height - offset.y),
            BOTTOM | BOTTOM_LEADING | BOTTOM_TRAILING if runs_down => {
                taken.bottom = taken.bottom.max(size.height + offset.y);
            }
            LEADING if !runs_down => taken.left = taken.left.max(size.width - offset.x),
            TRAILING if !runs_down => taken.right = taken.right.max(size.width + offset.x),
            _ => {}
        }
    }
    taken
}

/// Raises if any supplementary `elementKind` appears more than once in `plan`.
pub(super) fn check_duplicate_supplementaries(plan: &Plan) {
    let mut seen = std::collections::HashSet::new();
    let mut duplicates = Vec::new();
    let mut note = |kind: &str| {
        if !seen.insert(kind.to_string()) && !duplicates.iter().any(|other| other == kind) {
            duplicates.push(kind.to_string());
        }
    };
    fn walk(item: &Item, note: &mut dyn FnMut(&str)) {
        for badge in &item.badges {
            note(&badge.kind);
        }
        if let super::reading::Inside::Items { items, .. } = &item.inside {
            for child in items {
                walk(child, note);
            }
        }
    }
    for boundary in &plan.boundaries {
        note(&boundary.badge.kind);
    }
    walk(&plan.group, &mut note);
    if !duplicates.is_empty() {
        let reason = format!(
            "Error: Every supplementary must have a unique elementKind: duplicates detected: (\n    {}\n)",
            duplicates.join(",\n    ")
        );
        crate::apple::core_data::collections::raise_named("NSInternalInconsistencyException", reason);
    }
}

/// Views at the edges of a section, or of the whole layout without one: numbered among those of the same kind.
pub(super) fn edges<'plan>(boundaries: &'plan [Boundary], section: &[usize]) -> Vec<(&'plan Boundary, Element)> {
    let mut found: Vec<(&Boundary, Element)> = Vec::new();
    for boundary in boundaries {
        let kind = &boundary.badge.kind;
        let before = found.iter().filter(|(_, element)| element.kind == *kind).count();
        let path = section.iter().copied().chain([before]).collect();
        let element = Element::beside(Category::Supplementary, kind, path);
        found.push((boundary, element));
    }
    found
}

pub(super) fn lay(plan: &Plan, room: Room) -> Laid {
    let view = room.view;
    let across_safe = match room.runs_down {
        true => (room.safe.left, room.safe.right, 0.0, 0.0),
        false => (0.0, 0.0, room.safe.top, room.safe.bottom),
    };
    let (left, right, top, bottom) = across_safe;
    let outer = Size {
        width: view.width - left - right,
        height: view.height - top - bottom,
    };
    let insets = plan.insets;
    let within = Size {
        width: outer.width - insets.left - insets.right,
        height: outer.height - insets.top - insets.bottom,
    };
    let beside = if plan.boundaries_follow { within } else { outer };
    let taken = taken_by(
        edges(&plan.boundaries, &[room.section]),
        beside,
        room.runs_down,
        room.chosen,
    );
    // Where groups begin: along the scroll counted from the section's start, across it from the view's edge.
    let (before, after, near) = match room.runs_down {
        true => (
            taken.top + insets.top,
            insets.bottom + taken.bottom,
            left + insets.left + taken.left,
        ),
        false => (
            taken.left + insets.left,
            insets.right + taken.right,
            top + insets.top + taken.top,
        ),
    };
    let mut inside = Size {
        width: within.width - if room.runs_down { taken.left + taken.right } else { 0.0 },
        height: within.height - if room.runs_down { 0.0 } else { taken.top + taken.bottom },
    };
    if plan.sideways != 0 {
        match room.runs_down {
            true => inside.width = outer.width,
            false => inside.height = outer.height,
        }
    }
    let first = room.corner(room.start + before, near);
    let mut laid = Laid {
        start: room.start,
        end: room.start,
        spots: Vec::new(),
        inner: None,
    };
    let long = match plan.sideways {
        0 => lay_groups(plan, &room, inside, first, &mut laid),
        _ => lay_sideways(plan, &room, (inside, within), first, &mut laid),
    };
    laid.end = room.start + before + long + after;
    if let Some(rows) = &plan.rows {
        rows.finish(&mut laid, &room);
    }
    lay_edges(plan, &room, beside, taken, &mut laid);
    lay_backgrounds(plan, &room, &mut laid);
    laid
}

// ----- Its groups -----

fn solve_groups(plan: &Plan, room: &Room, inside: Size) -> Vec<Block> {
    let cell = |item: usize| (room.chosen)(&Element::cell(room.section, item));
    let badge = |kind: &str, item: usize| {
        let element = Element::beside(Category::Supplementary, kind, vec![room.section, item]);
        (room.chosen)(&element)
    };
    let custom_cache: std::cell::RefCell<std::collections::HashMap<(Id, u64, u64), Vec<(Rect, isize)>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
    let cached_custom = |provider: Id, size: Size| {
        let key = (provider, size.width.to_bits(), size.height.to_bits());
        if let Some(found) = custom_cache.borrow().get(&key) {
            return found.clone();
        }
        let made = (room.custom)(provider, size);
        custom_cache.borrow_mut().insert(key, made.clone());
        made
    };
    let mut supply = Supply {
        next: 0,
        end: room.count,
        cell: &cell,
        badge: &badge,
        custom: &cached_custom,
        group_badges: std::collections::HashMap::new(),
    };
    let mut groups = Vec::new();
    while supply.next < supply.end {
        let before = supply.next;
        groups.push(solve(&plan.group, inside, (None, None), &mut supply));
        if supply.next == before {
            // A group without a single item would go on for ever.
            break;
        }
    }
    groups
}

fn add_block(block: Block, corner: Point, room: &Room, lifted: isize, inner: bool, laid: &mut Laid) {
    let moved = |rect: Rect| Rect {
        origin: Point {
            x: rect.origin.x + corner.x,
            y: rect.origin.y + corner.y,
        },
        size: rect.size,
    };
    for cell in block.cells {
        laid.spots.push(Spot {
            element: Element::cell(room.section, cell.item),
            frame: moved(cell.frame),
            depth: cell.depth + lifted,
            free: cell.free,
            hidden: false,
            sticks: None,
            inner,
        });
    }
    for badge in block.badges {
        laid.spots.push(Spot {
            element: Element::beside(Category::Supplementary, &badge.kind, vec![room.section, badge.item]),
            frame: moved(badge.frame),
            depth: badge.depth,
            free: badge.free,
            hidden: false,
            sticks: None,
            inner,
        });
    }
}

/// How much higher cells lie when there is something behind them.
fn lift(plan: &Plan) -> isize {
    isize::from(!plan.backgrounds.is_empty())
}

/// Puts the groups one after another along the scroll; answers how long they are together.
fn lay_groups(plan: &Plan, room: &Room, inside: Size, first: Point, laid: &mut Laid) -> f64 {
    let mut at = 0.0;
    for (place, block) in solve_groups(plan, room, inside).into_iter().enumerate() {
        if place > 0 {
            at += plan.gap;
        }
        let corner = match room.runs_down {
            true => Point {
                x: first.x,
                y: first.y + at,
            },
            false => Point {
                x: first.x + at,
                y: first.y,
            },
        };
        let along = room.along(block.size);
        let unused = if block.runs_down == room.runs_down {
            block.empty
        } else {
            0.0
        };
        add_block(block, corner, room, lift(plan), false, laid);
        at += along - unused;
    }
    at
}

/// Puts the groups beside each other in a part that scrolls by itself; answers how much of the outer scroll it takes.
fn lay_sideways(plan: &Plan, room: &Room, sizes: (Size, Size), first: Point, laid: &mut Laid) -> f64 {
    let (inside, shown) = sizes;
    let mut at = 0.0;
    let mut broad: f64 = 0.0;
    let mut stops = Vec::new();
    for (place, block) in solve_groups(plan, room, inside).into_iter().enumerate() {
        if place > 0 {
            at += plan.gap;
        }
        let (corner, long) = match room.runs_down {
            true => (
                Point {
                    x: first.x + at,
                    y: first.y,
                },
                block.size.width,
            ),
            false => (
                Point {
                    x: first.x,
                    y: first.y + at,
                },
                block.size.height,
            ),
        };
        broad = broad.max(room.along(block.size));
        add_block(block, corner, room, lift(plan), true, laid);
        stops.push((at, long));
        at += long;
    }
    let (size, content) = match room.runs_down {
        true => (
            Size {
                width: shown.width,
                height: broad,
            },
            Size {
                width: at,
                height: broad,
            },
        ),
        false => (
            Size {
                width: broad,
                height: shown.height,
            },
            Size {
                width: broad,
                height: at,
            },
        ),
    };
    laid.inner = Some(Inner {
        frame: Rect { origin: first, size },
        content,
        insets: plan.insets,
        stops,
    });
    broad
}

// ----- Views at its edges -----

/// Where a view of `size` lies in or at an area, by `NSRectAlignment`.
fn aligned(area: Rect, size: Size, alignment: usize) -> Point {
    let Rect { origin, size: room } = area;
    let (middle_x, middle_y) = ((room.width - size.width) / 2.0, (room.height - size.height) / 2.0);
    let (right, below) = (room.width - size.width, room.height - size.height);
    let (x, y) = match alignment {
        TOP => (middle_x, 0.0),
        TOP_LEADING => (0.0, 0.0),
        LEADING => (0.0, middle_y),
        BOTTOM_LEADING => (0.0, below),
        BOTTOM => (middle_x, below),
        BOTTOM_TRAILING => (right, below),
        TRAILING => (right, middle_y),
        TOP_TRAILING => (right, 0.0),
        _ => (middle_x, middle_y),
    };
    Point {
        x: origin.x + x,
        y: origin.y + y,
    }
}

fn lay_edges(plan: &Plan, room: &Room, beside: Size, taken: Insets, laid: &mut Laid) {
    let insets = if plan.boundaries_follow {
        plan.insets
    } else {
        Insets::default()
    };
    let across = match room.runs_down {
        true => room.safe.left + insets.left,
        false => room.safe.top + insets.top,
    };
    let long = laid.end - laid.start;
    let area = Rect {
        origin: room.corner(laid.start, across),
        size: match room.runs_down {
            true => Size {
                width: beside.width,
                height: long,
            },
            false => Size {
                width: long,
                height: beside.height,
            },
        },
    };
    for (boundary, element) in edges(&plan.boundaries, &[room.section]) {
        laid.spots.push(place_boundary(
            boundary,
            element,
            (area, taken),
            beside,
            room.runs_down,
            room.chosen,
        ));
    }
}

/// A head, foot or side at its place in an area, or beside what it leaves for the content.
pub(super) fn place_boundary(
    boundary: &Boundary,
    element: Element,
    (area, taken): (Rect, Insets),
    room: Size,
    runs_down: bool,
    chosen: &dyn Fn(&Element) -> Option<Size>,
) -> Spot {
    let size = badge_size(&boundary.badge, room, chosen(&element));
    let mut corner = aligned(area, size, boundary.alignment);
    if boundary.extends {
        match boundary.alignment {
            TOP | TOP_LEADING | TOP_TRAILING if runs_down => corner.y += taken.top - size.height,
            BOTTOM | BOTTOM_LEADING | BOTTOM_TRAILING if runs_down => corner.y += size.height - taken.bottom,
            LEADING if !runs_down => corner.x += taken.left - size.width,
            TRAILING if !runs_down => corner.x += size.width - taken.right,
            _ => {}
        }
    }
    let frame = Rect::new(
        corner.x + boundary.offset.x,
        corner.y + boundary.offset.y,
        size.width,
        size.height,
    );
    let at_end = matches!(boundary.alignment, BOTTOM | BOTTOM_LEADING | BOTTOM_TRAILING | TRAILING);
    Spot {
        element,
        frame: inset_by(frame, boundary.badge.insets),
        depth: boundary.badge.depth,
        free: (boundary.badge.wide.is_free(), boundary.badge.high.is_free()),
        hidden: false,
        sticks: boundary.sticks.then_some(at_end),
        inner: false,
    }
}

// ----- Its background -----

fn lay_backgrounds(plan: &Plan, room: &Room, laid: &mut Laid) {
    let long = laid.end - laid.start;
    let area = Rect {
        origin: room.corner(laid.start, 0.0),
        size: match room.runs_down {
            true => Size {
                width: room.view.width,
                height: long,
            },
            false => Size {
                width: long,
                height: room.view.height,
            },
        },
    };
    for (place, (kind, insets, depth)) in plan.backgrounds.iter().enumerate() {
        let same = plan.backgrounds[..place]
            .iter()
            .filter(|(other, ..)| other == kind)
            .count();
        laid.spots.push(Spot {
            element: Element::beside(Category::Decoration, kind, vec![room.section, same]),
            frame: inset_by(area, *insets),
            depth: *depth,
            free: (false, false),
            hidden: false,
            sticks: None,
            inner: false,
        });
    }
}
