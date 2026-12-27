//! `UICollectionViewCompositionalLayout` itself: asking for sections, putting them after each other, and answering.
//!
//! Used by `super::register` and `super::super::{layout, flow, showing}`. Uses `super::{reading, sections, sideways}`,
//! `super::super::{attributes, calls, layout, showing, view}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, what is known, the environment a game is told, preparing, answers,
//! what follows the scroll, new bounds and sizes, and visible items.

use std::collections::HashMap;
use std::sync::Mutex;

use super::list::{section_in, SETTINGS};
use super::reading::{boundary, list, Boundary};
use super::sections::{
    check_duplicate_supplementaries, edges, lay, place_boundary, taken_by, Inner, Laid, Plan, Room, Spot,
};
use super::{list_parts, sideways};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::collections::calls::{bounds_of, meets, path_of};
use crate::apple::screens::controls::collections::state::Maker;
use crate::apple::screens::controls::collections::view::insets_of;
use crate::apple::screens::controls::collections::{attributes, layout, showing, Category, Element};
use crate::apple::screens::controls::helpers::{get_id, Insets};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Pair, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const LAYOUT: &str = "UICollectionViewCompositionalLayout";
/// Marks a context that is only about a view having chosen its size.
const ONLY_SIZES: &str = "onlySizesChanged";

const TABLES: &[Described] = &[
    Described {
        name: "UICollectionViewCompositionalLayoutConfiguration",
        properties: &[
            ("scrollDirection", Whole(0)),
            ("interSectionSpacing", Real(0.0)),
            ("boundarySupplementaryItems", Copied),
            ("contentInsetsReference", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: LAYOUT,
        parent: "UICollectionViewLayout",
        properties: &[
            ("section", Copied),
            ("sectionProvider", Copied),
            ("configuration", Copied),
        ],
        of_object: &[
            ("initWithSection:", Fill(&["section"])),
            ("initWithSection:configuration:", Fill(&["section", "configuration"])),
            ("initWithSectionProvider:", Fill(&["sectionProvider"])),
            (
                "initWithSectionProvider:configuration:",
                Fill(&["sectionProvider", "configuration"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "_NSCollectionLayoutContainer",
        properties: &[
            ("contentSize", Pair("contentSize.h")),
            ("effectiveContentSize", Pair("effectiveContentSize.h")),
        ],
        ..BARE
    },
    Described {
        name: "_NSCollectionLayoutEnvironment",
        properties: &[("container", Strong), ("traitCollection", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(TABLES);
    methods(
        runtime::class_named("_NSCollectionLayoutContainer"),
        &[
            ("contentInsets", no_insets as usize),
            ("effectiveContentInsets", no_insets as usize),
        ],
    );
    methods(
        runtime::class_named(LAYOUT),
        &[
            ("configuration", configuration as usize),
            ("setConfiguration:", set_configuration as usize),
            ("prepareLayout", prepare as usize),
            ("invalidateLayoutWithContext:", invalidate_with as usize),
            ("collectionViewContentSize", content_size as usize),
            ("layoutAttributesForElementsInRect:", attributes_in as usize),
            ("layoutAttributesForItemAtIndexPath:", attributes_for_item as usize),
            (
                "layoutAttributesForSupplementaryViewOfKind:atIndexPath:",
                attributes_beside as usize,
            ),
            (
                "layoutAttributesForDecorationViewOfKind:atIndexPath:",
                attributes_of_decoration as usize,
            ),
            ("shouldInvalidateLayoutForBoundsChange:", changes_with as usize),
            (
                "shouldInvalidateLayoutForPreferredLayoutAttributes:withOriginalAttributes:",
                changes_with_size as usize,
            ),
            (
                "invalidationContextForPreferredLayoutAttributes:withOriginalAttributes:",
                context_for_size as usize,
            ),
        ],
    );
}

pub(in crate::apple::screens::controls::collections) fn is_ours(layout: Id) -> bool {
    layout != 0 && runtime::is_kind_of(layout, runtime::class_named(LAYOUT))
}

pub(in crate::apple::screens::controls::collections) fn own_decoration(kind: &str) -> Option<Maker> {
    list_parts::decoration_class(kind).map(Maker::Class)
}

// ----- What is known -----

#[derive(Default)]
struct Known {
    /// What the game said about each section.
    plans: Option<Vec<Plan>>,
    /// Sizes that views chose.
    chosen: HashMap<Element, Size>,
    laid: Vec<Laid>,
    /// Heads and feet of the whole layout.
    whole: Vec<Spot>,
    size: Size,
    runs_down: bool,
}

static KNOWN: Mutex<Option<HashMap<Id, Known>>> = Mutex::new(None);

fn known<Answer>(this: Id, action: impl FnOnce(&mut Known) -> Answer) -> Answer {
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(known.get_or_insert_with(HashMap::new).entry(this).or_default())
}

fn release_plans(plans: Option<Vec<Plan>>) {
    for plan in plans.into_iter().flatten() {
        counted::autorelease(plan.object);
    }
}

pub(in crate::apple::screens::controls::collections) fn forget(this: Id) {
    let old = {
        let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        known.as_mut().and_then(|known| known.remove(&this))
    };
    release_plans(old.and_then(|old| old.plans));
}

/// The part of a section that scrolls by itself.
pub(super) fn inner_of(this: Id, section: usize) -> Option<(Inner, usize, Id)> {
    known(this, |known| {
        let inner = known.laid.get(section)?.inner.clone()?;
        let plan = known.plans.as_ref()?.get(section)?;
        Some((inner, plan.sideways, plan.object))
    })
}

/// The section object a game gave for a section, or 0.
pub(super) fn section_object(this: Id, section: usize) -> Id {
    known(this, |known| {
        let plan = known.plans.as_ref().and_then(|plans| plans.get(section));
        plan.map_or(0, |plan| plan.object)
    })
}

pub(super) fn runs_down(this: Id) -> bool {
    known(this, |known| known.runs_down)
}

// ----- The environment a game is told -----

extern "C" fn no_insets(_: Id, _: Sel) -> Insets {
    Insets::default()
}

fn made(class: &str) -> Id {
    let class = runtime::class_named(class);
    counted::autorelease(runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

/// What sections are asked for: the room there is, and the traits of the view.
fn environment(view: Id, size: Size, safe: Insets) -> Id {
    let container = made("_NSCollectionLayoutContainer");
    let effective = Size {
        width: size.width - safe.left - safe.right,
        height: size.height - safe.top - safe.bottom,
    };
    for (key, value) in [
        ("contentSize", size.width),
        ("contentSize.h", size.height),
        ("effectiveContentSize", effective.width),
        ("effectiveContentSize.h", effective.height),
    ] {
        property_set(container, key, value.to_bits());
    }
    let made = made("_NSCollectionLayoutEnvironment");
    property_set_object(made, "container", container);
    property_set_object(made, "traitCollection", runtime::send(view, "traitCollection", &[]));
    made
}

/// What a custom group's block answers for a room.
fn ask_custom(view: Id, provider: Id, room: Size) -> Vec<(Rect, isize)> {
    let header = provider as *const BlockHeader;
    let call: extern "C" fn(Id, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let items = call(provider, environment(view, room, Insets::default()));
    if items == 0 {
        return Vec::new();
    }
    let items = collections::array_items(items).into_iter();
    let place = |item: Id| (ask(item, "frame"), runtime::send(item, "zIndex", &[]) as isize);
    items.map(place).collect()
}

// ----- Preparing -----

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    if get_id(this, "configuration") == 0 {
        let made = made("UICollectionViewCompositionalLayoutConfiguration");
        property_set_object(this, "configuration", made);
    }
    get_id(this, "configuration")
}

extern "C" fn set_configuration(this: Id, _: Sel, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, "configuration", copy);
    counted::release(copy);
    runtime::send(this, "invalidateLayout", &[]);
}

/// What the edges of the view keep clear across the scroll, unless the game wants to do without.
fn safe_insets(view: Id, this: Id) -> Insets {
    const NONE: usize = 1;
    const MARGINS: usize = 3;
    let reference = runtime::send(configuration(this, 0), "contentInsetsReference", &[]);
    match reference {
        NONE => Insets::default(),
        MARGINS => ask(view, "layoutMargins"),
        _ => ask(view, "safeAreaInsets"),
    }
}

/// Asks for a section, as a game's block or its one section says.
fn plan(this: Id, section: usize, environment: Id) -> Option<Plan> {
    let provider = get_id(this, "sectionProvider");
    let object = match provider {
        0 => match get_id(this, SETTINGS) {
            0 => get_id(this, "section"),
            settings => section_in(settings, environment),
        },
        provider => {
            let header = provider as *const BlockHeader;
            let call: extern "C" fn(Id, usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
            call(provider, section, environment)
        }
    };
    (object != 0).then(|| Plan::read(object))
}

extern "C-unwind" fn prepare(this: Id, _: Sel) {
    let view = get_id(this, layout::VIEW);
    if view == 0 {
        return;
    }
    let counts = showing::counts(view);
    let size = bounds_of(view).size;
    let settings = configuration(this, 0);
    let safe = safe_insets(view, this);
    let runs_down = runtime::send(settings, "scrollDirection", &[]) == 0;
    // Insets of the content across the scroll make its room smaller.
    let room = match runs_down {
        true => Size {
            width: size.width - own_insets(view).0,
            height: size.height,
        },
        false => Size {
            width: size.width,
            height: size.height - own_insets(view).1,
        },
    };
    let old = known(this, |known| known.plans.take());
    let plans = match old {
        Some(old) if old.len() == counts.len() => old,
        old => {
            release_plans(old);
            let environment = environment(view, room, across(safe, runs_down));
            let plans: Option<Vec<Plan>> = (0..counts.len())
                .map(|section| plan(this, section, environment))
                .collect();
            plans.unwrap_or_else(|| {
                let reason =
                    "Invalid section definition. Please specify a valid section definition when content is to be \
                              rendered for a section. This is a client error.";
                collections::raise_named("NSInternalInconsistencyException", reason.into());
                Vec::new()
            })
        }
    };
    for plan in &plans {
        check_duplicate_supplementaries(plan);
    }
    let chosen = known(this, |known| known.chosen.clone());
    let chosen = |element: &Element| chosen.get(element).copied();
    let custom = |provider: Id, room: Size| ask_custom(view, provider, room);
    let boundaries: Vec<Boundary> = list(settings, "boundarySupplementaryItems")
        .into_iter()
        .map(boundary)
        .collect();
    let around = taken_by(edges(&boundaries, &[]), room, runs_down, &chosen);
    let mut start = if runs_down { around.top } else { around.left };
    let gap: f64 = ask(settings, "interSectionSpacing");
    let mut laid: Vec<Laid> = Vec::new();
    for (section, plan) in plans.iter().enumerate() {
        if section > 0 {
            start += gap;
        }
        let section = lay(
            plan,
            Room {
                section,
                count: counts[section],
                is_last: section + 1 == counts.len(),
                start,
                view: room,
                safe: across(safe, runs_down),
                runs_down,
                chosen: &chosen,
                custom: &custom,
            },
        );
        start = section.end;
        laid.push(section);
    }
    let end = start + if runs_down { around.bottom } else { around.right };
    let size = match runs_down {
        true => Size {
            width: room.width,
            height: end,
        },
        false => Size {
            width: end,
            height: room.height,
        },
    };
    let area = Rect {
        origin: Point::default(),
        size,
    };
    let whole = edges(&boundaries, &[])
        .into_iter()
        .map(|(boundary, element)| place_boundary(boundary, element, (area, around), room, runs_down, &chosen))
        .collect();
    known(this, |known| {
        known.plans = Some(plans);
        known.laid = laid;
        known.whole = whole;
        known.size = size;
        known.runs_down = runs_down;
    });
}

/// The game's own insets left and right, and above and below, without what bars take.
fn own_insets(view: Id) -> (f64, f64) {
    let own: Insets = ask(view, "contentInset");
    (own.left + own.right, own.top + own.bottom)
}

/// Only what lies across the scroll; along it the scroll view itself keeps clear of bars.
fn across(insets: Insets, runs_down: bool) -> Insets {
    match runs_down {
        true => Insets {
            top: 0.0,
            bottom: 0.0,
            ..insets
        },
        false => Insets {
            left: 0.0,
            right: 0.0,
            ..insets
        },
    }
}

extern "C" fn invalidate_with(this: Id, selector: Sel, context: Id) {
    if get_id(context, ONLY_SIZES) == 0 {
        let everything = layout::everything_is_old(context);
        let old = known(this, |known| {
            if everything {
                known.chosen.clear();
            }
            known.plans.take()
        });
        release_plans(old);
    }
    let base = runtime::class_named("UICollectionViewLayout");
    let up = runtime::lock().lookup(base, selector);
    if let Some(up) = up {
        let up: extern "C" fn(Id, Sel, Id) = unsafe { std::mem::transmute(up) };
        up(this, selector, context);
    }
}

/// After a change of items the sizes that views chose belong to other paths.
pub(in crate::apple::screens::controls::collections) fn move_sizes(
    this: Id,
    after: &dyn Fn(&Element) -> Option<Element>,
) {
    known(this, |known| {
        let old = std::mem::take(&mut known.chosen);
        known.chosen = old
            .into_iter()
            .filter_map(|(element, size)| Some((after(&element)?, size)))
            .collect();
    });
}

// ----- Answers -----

extern "C" fn content_size(this: Id, _: Sel) -> Size {
    known(this, |known| known.size)
}

/// Where a spot is now: some follow the scroll, some lie in a part that was scrolled by itself.
fn frame_now(spot: &Spot, laid: Option<&Laid>, seen: Rect, runs_down: bool, inner_offset: Point) -> Rect {
    let mut frame = spot.frame;
    if spot.inner {
        frame.origin.x -= inner_offset.x;
        frame.origin.y -= inner_offset.y;
    }
    let Some(at_end) = spot.sticks else {
        return frame;
    };
    let (start, end) = laid.map_or((f64::MIN, f64::MAX), |laid| (laid.start, laid.end));
    let (origin, size, first, long) = match runs_down {
        true => (&mut frame.origin.y, frame.size.height, seen.origin.y, seen.size.height),
        false => (&mut frame.origin.x, frame.size.width, seen.origin.x, seen.size.width),
    };
    *origin = match at_end {
        true => origin.min((first + long - size).max(start)),
        false => origin.max(first.min(end - size)),
    };
    frame
}

/// Attributes for a spot. Those that follow the scroll lie above their section's cells.
fn attributes_for(this: Id, spot: &Spot, frame: Rect) -> Id {
    let made = attributes::new(layout::attributes_class_of(this), &spot.element, frame);
    attributes::put_depth(made, spot.depth);
    attributes::put_free(made, spot.free.0, spot.free.1);
    attributes::put_hidden(made, spot.hidden);
    attributes::put_inner(made, spot.inner);
    made
}

/// What the player sees of the content, without what lies under bars.
fn seen(view: Id) -> Rect {
    let bounds = bounds_of(view);
    let inset = insets_of(view);
    Rect::new(
        bounds.origin.x + inset.left,
        bounds.origin.y + inset.top,
        bounds.size.width - inset.left - inset.right,
        bounds.size.height - inset.top - inset.bottom,
    )
}

/// The spots `wanted` accepts with the frames they have now.
fn spots(this: Id, wanted: impl Fn(&Spot, Rect) -> bool) -> Vec<(Spot, Rect)> {
    let view = get_id(this, layout::VIEW);
    if view == 0 {
        return Vec::new();
    }
    let seen = seen(view);
    let offsets = sideways::offsets(view);
    known(this, |known| {
        let mut found = Vec::new();
        for (section, laid) in known.laid.iter().enumerate() {
            let offset = offsets.get(&section).copied().unwrap_or_default();
            for spot in &laid.spots {
                let frame = frame_now(spot, Some(laid), seen, known.runs_down, offset);
                if wanted(spot, frame) {
                    found.push((spot.clone(), frame));
                }
            }
        }
        for spot in &known.whole {
            let frame = frame_now(spot, None, seen, known.runs_down, Point::default());
            if wanted(spot, frame) {
                found.push((spot.clone(), frame));
            }
        }
        found
    })
}

extern "C" fn attributes_in(this: Id, _: Sel, rect: Rect) -> Id {
    let whole = known(this, |known| Rect {
        origin: Point::default(),
        size: known.size,
    });
    // What a section places beside the content is never seen.
    let found = spots(this, |spot, frame| {
        meets(frame, rect) && (spot.inner || spot.element.category != Category::Cell || meets(frame, whole))
    });
    let list: Vec<Id> = found
        .iter()
        .map(|(spot, frame)| attributes_for(this, spot, *frame))
        .collect();
    collections::array_autoreleased(&list)
}

fn attributes_of(this: Id, element: Element) -> Id {
    let found = spots(this, |spot, _| spot.element == element);
    found
        .first()
        .map_or(0, |(spot, frame)| attributes_for(this, spot, *frame))
}

extern "C" fn attributes_for_item(this: Id, _: Sel, path: Id) -> Id {
    attributes_of(this, Element::beside(Category::Cell, "", path_of(path)))
}

extern "C" fn attributes_beside(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = Element::beside(Category::Supplementary, &string::get(kind), path_of(path));
    attributes_of(this, element)
}

extern "C" fn attributes_of_decoration(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = Element::beside(Category::Decoration, &string::get(kind), path_of(path));
    attributes_of(this, element)
}

// ----- New bounds and sizes -----

extern "C" fn changes_with(this: Id, _: Sel, bounds: Rect) -> bool {
    let view = get_id(this, layout::VIEW);
    if view == 0 {
        return false;
    }
    let old = bounds_of(view);
    let sticks = known(this, |known| {
        let mut all = known.laid.iter().flat_map(|laid| &laid.spots).chain(&known.whole);
        all.any(|spot| spot.sticks.is_some())
    });
    old.size != bounds.size || (sticks && old != bounds)
}

extern "C" fn changes_with_size(this: Id, _: Sel, preferred: Id, original: Id) -> bool {
    let element = attributes::element_of(original);
    let free = attributes::free(original);
    let (new, old): (Size, Size) = (ask(preferred, "size"), ask(original, "size"));
    let chosen = Size {
        width: if free.0 { new.width } else { old.width },
        height: if free.1 { new.height } else { old.height },
    };
    if chosen == old {
        return false;
    }
    known(this, |known| known.chosen.insert(element, chosen));
    true
}

/// What lies above the place shown must not push it away when it turns out larger.
extern "C" fn context_for_size(this: Id, _: Sel, preferred: Id, original: Id) -> Id {
    let context = layout::new_context(this);
    property_set(context, ONLY_SIZES, 1);
    let view = get_id(this, layout::VIEW);
    let frame = attributes::frame_of(original);
    let (new, runs_down): (Size, bool) = (ask(preferred, "size"), runs_down(this));
    let bounds = bounds_of(view);
    let moving = [ask::<bool>(view, "isDragging"), ask::<bool>(view, "isDecelerating")].contains(&true);
    if moving && runs_down && frame.origin.y < bounds.origin.y {
        let shift = Point {
            x: 0.0,
            y: new.height - frame.size.height,
        };
        property_set(context, "contentOffsetAdjustment", shift.x.to_bits());
        property_set(context, "contentOffsetAdjustment.y", shift.y.to_bits());
    }
    context
}

// ----- Visible items -----

/// Lets a game change the items it sees, as each section's block does while the content scrolls.
pub(in crate::apple::screens::controls::collections) fn showed(this: Id, wanted: &[(Element, Id)], bounds: Rect) {
    if !is_ours(this) {
        return;
    }
    let view = get_id(this, layout::VIEW);
    let sections: Vec<(usize, Id)> = known(this, |known| {
        let plans = known.plans.iter().flatten().enumerate();
        plans.map(|(section, plan)| (section, plan.object)).collect()
    });
    let offsets = sideways::offsets(view);
    for (section, object) in sections {
        let handler = runtime::send(object, "visibleItemsInvalidationHandler", &[]);
        if handler == 0 {
            continue;
        }
        let items: Vec<Id> = wanted
            .iter()
            .filter(|(element, _)| element.path.first() == Some(&section) && element.path.len() == 2)
            .map(|(_, attributes)| *attributes)
            .collect();
        let offset = offsets.get(&section).copied().unwrap_or(bounds.origin);
        let header = handler as *const BlockHeader;
        let call: extern "C" fn(Id, Id, Point, Id) = unsafe { std::mem::transmute((*header).invoke) };
        call(
            handler,
            collections::array_autoreleased(&items),
            offset,
            environment(view, bounds.size, Insets::default()),
        );
    }
}
