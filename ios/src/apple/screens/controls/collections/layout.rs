//! `UICollectionViewLayout`, what a game builds its own layouts on, and the contexts that tell what became old.
//!
//! Used by `super::{register, showing, updates, flow, compositional}`. Uses `super::{attributes, calls, state, updates}`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, contexts, becoming old, what a plain layout answers, decoration views, sizes
//! that cells choose, and appearing and disappearing.

use std::collections::HashMap;
use std::sync::Mutex;

use super::calls::{path_of, paths_id};
use super::state::{with, Maker};
use super::{attributes, showing, updates, Element};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{get_id, later, OBJECT_INSTANCE_SIZE};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Pair};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Where a layout keeps the view it belongs to, without holding it.
pub(super) const VIEW: &str = "collectionView";
const EVERYTHING: &str = "invalidateEverything";
const COUNTS: &str = "invalidateDataSourceCounts";
const ITEMS: &str = "invalidatedItemIndexPaths";
const BESIDE: &str = "invalidatedSupplementaryIndexPaths";
const DECORATION: &str = "invalidatedDecorationIndexPaths";

const CONTEXTS: &[Described] = &[
    Described {
        name: "UICollectionViewLayoutInvalidationContext",
        properties: &[
            (EVERYTHING, Flag(false)),
            (COUNTS, Flag(false)),
            (ITEMS, Copied),
            (BESIDE, Copied),
            (DECORATION, Copied),
            ("previousIndexPathsForInteractivelyMovingItems", Copied),
            ("targetIndexPathsForInteractivelyMovingItems", Copied),
            ("contentOffsetAdjustment", Pair("contentOffsetAdjustment.y")),
            ("contentSizeAdjustment", Pair("contentSizeAdjustment.h")),
            ("interactiveMovementTarget", Pair("interactiveMovementTarget.y")),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionViewFlowLayoutInvalidationContext",
        parent: "UICollectionViewLayoutInvalidationContext",
        properties: &[
            ("invalidateFlowLayoutDelegateMetrics", Flag(true)),
            ("invalidateFlowLayoutAttributes", Flag(true)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CONTEXTS);
    methods(
        runtime::class_named("UICollectionViewLayoutInvalidationContext"),
        &[
            ("invalidateItemsAtIndexPaths:", add_items as usize),
            (
                "invalidateSupplementaryElementsOfKind:atIndexPaths:",
                add_beside as usize,
            ),
            (
                "invalidateDecorationElementsOfKind:atIndexPaths:",
                add_decoration as usize,
            ),
        ],
    );
    let layout = define_class("UICollectionViewLayout", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        layout,
        &[
            ("layoutAttributesClass", attributes_class as usize),
            ("invalidationContextClass", context_class as usize),
        ],
    );
    methods(layout, &asked_of_layout());
    methods(layout, &appearing_and_disappearing());
}

fn asked_of_layout() -> [(&'static str, usize); 25] {
    [
        ("collectionView", view as usize),
        ("invalidateLayout", invalidate as usize),
        ("invalidateLayoutWithContext:", invalidate_with as usize),
        ("prepareLayout", nothing as usize),
        ("collectionViewContentSize", no_size as usize),
        ("layoutAttributesForElementsInRect:", none_in as usize),
        ("layoutAttributesForItemAtIndexPath:", none_for as usize),
        (
            "layoutAttributesForSupplementaryViewOfKind:atIndexPath:",
            none_of as usize,
        ),
        ("layoutAttributesForDecorationViewOfKind:atIndexPath:", none_of as usize),
        ("shouldInvalidateLayoutForBoundsChange:", stays_for as usize),
        ("invalidationContextForBoundsChange:", context_for_bounds as usize),
        (
            "shouldInvalidateLayoutForPreferredLayoutAttributes:withOriginalAttributes:",
            stays_for_size as usize,
        ),
        (
            "invalidationContextForPreferredLayoutAttributes:withOriginalAttributes:",
            context_for_size as usize,
        ),
        (
            "targetContentOffsetForProposedContentOffset:withScrollingVelocity:",
            same_target as usize,
        ),
        ("targetContentOffsetForProposedContentOffset:", same_point as usize),
        ("prepareForAnimatedBoundsChange:", nothing_for_rect as usize),
        ("finalizeAnimatedBoundsChange", nothing as usize),
        ("prepareForTransitionToLayout:", nothing_for as usize),
        ("prepareForTransitionFromLayout:", nothing_for as usize),
        ("finalizeLayoutTransition", nothing as usize),
        ("registerClass:forDecorationViewOfKind:", register_class as usize),
        ("registerNib:forDecorationViewOfKind:", register_nib as usize),
        ("developmentLayoutDirection", left_to_right as usize),
        ("flipsHorizontallyInOppositeLayoutDirection", no_flip as usize),
        ("dealloc", dealloc as usize),
    ]
}

fn appearing_and_disappearing() -> [(&'static str, usize); 12] {
    [
        ("prepareForCollectionViewUpdates:", nothing_for as usize),
        ("finalizeCollectionViewUpdates", nothing as usize),
        (
            "initialLayoutAttributesForAppearingItemAtIndexPath:",
            first_of_item as usize,
        ),
        (
            "finalLayoutAttributesForDisappearingItemAtIndexPath:",
            last_of_item as usize,
        ),
        (
            "initialLayoutAttributesForAppearingSupplementaryElementOfKind:atIndexPath:",
            first_beside as usize,
        ),
        (
            "finalLayoutAttributesForDisappearingSupplementaryElementOfKind:atIndexPath:",
            last_beside as usize,
        ),
        (
            "initialLayoutAttributesForAppearingDecorationElementOfKind:atIndexPath:",
            first_decoration as usize,
        ),
        (
            "finalLayoutAttributesForDisappearingDecorationElementOfKind:atIndexPath:",
            last_decoration as usize,
        ),
        ("indexPathsToDeleteForSupplementaryViewOfKind:", no_paths as usize),
        ("indexPathsToDeleteForDecorationViewOfKind:", no_paths as usize),
        ("indexPathsToInsertForSupplementaryViewOfKind:", no_paths as usize),
        ("indexPathsToInsertForDecorationViewOfKind:", no_paths as usize),
    ]
}

extern "C" fn nothing(_: Id, _: Sel) {}
extern "C" fn nothing_for(_: Id, _: Sel, _: Id) {}
extern "C" fn nothing_for_rect(_: Id, _: Sel, _: Rect) {}

/// Forgets what is remembered about a layout that is going away.
extern "C" fn dealloc(this: Id, selector: Sel) {
    super::flow::forget(this);
    super::compositional::forget(this);
    {
        let mut all = DECORATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(all) = all.as_mut() {
            all.retain(|(layout, _), _| *layout != this);
        }
    }
    let object = runtime::class_named("NSObject");
    let up = runtime::lock().lookup(object, selector);
    if let Some(up) = up {
        let up: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(up) };
        up(this, selector);
    }
}

// ----- Contexts -----

/// A context of the class this layout wants.
pub(super) fn new_context(layout: Id) -> Id {
    let class = runtime::lock().class_of(layout);
    let class = runtime::send(class, "invalidationContextClass", &[]);
    counted::autorelease(runtime::send(runtime::send(class, "alloc", &[]), "init", &[]))
}

fn add_paths(this: Id, key: &'static str, new: Vec<Id>) {
    let mut all = match get_id(this, key) {
        0 => Vec::new(),
        old => collections::array_items(old),
    };
    all.extend(new);
    let list = collections::array_from(&all);
    property_set_object(this, key, list);
    counted::release(list);
}

extern "C" fn add_items(this: Id, _: Sel, paths: Id) {
    if paths != 0 {
        add_paths(this, ITEMS, collections::array_items(paths));
    }
}

fn add_of_kind(this: Id, key: &'static str, kind: Id, paths: Id) {
    if kind == 0 || paths == 0 {
        return;
    }
    let class = runtime::class_named("NSMutableDictionary");
    let all = runtime::send(class, "dictionary", &[]);
    let old = get_id(this, key);
    if old != 0 {
        runtime::send(all, "setDictionary:", &[old]);
    }
    let before = runtime::send(all, "objectForKey:", &[kind]);
    let whole = match before {
        0 => paths,
        before => runtime::send(before, "arrayByAddingObjectsFromArray:", &[paths]),
    };
    runtime::send(all, "setObject:forKey:", &[whole, kind]);
    property_set_object(this, key, all);
}

extern "C" fn add_beside(this: Id, _: Sel, kind: Id, paths: Id) {
    add_of_kind(this, BESIDE, kind, paths);
}

extern "C" fn add_decoration(this: Id, _: Sel, kind: Id, paths: Id) {
    add_of_kind(this, DECORATION, kind, paths);
}

pub(super) fn says(context: Id, key: &'static str) -> bool {
    property_get(context, key) == Some(1)
}

/// Whether the number of items may have changed.
pub(super) fn counts_are_old(context: Id) -> bool {
    says(context, COUNTS) || says(context, EVERYTHING)
}

pub(super) fn everything_is_old(context: Id) -> bool {
    says(context, EVERYTHING)
}

// ----- Becoming old -----

/// Everything a layout knows is old, the number of items too.
pub(super) fn invalidate_all(layout: Id) {
    let context = new_context(layout);
    property_set(context, EVERYTHING, 1);
    property_set(context, COUNTS, 1);
    runtime::send(layout, "invalidateLayoutWithContext:", &[context]);
}

/// For a change of some items: the counts are old, and places may be.
pub(super) fn invalidate_for_change(layout: Id, counts_changed: bool) {
    let context = new_context(layout);
    property_set(context, COUNTS, counts_changed.into());
    runtime::send(layout, "invalidateLayoutWithContext:", &[context]);
}

extern "C" fn invalidate(this: Id, _: Sel) {
    let context = new_context(this);
    runtime::send(this, "invalidateLayoutWithContext:", &[context]);
}

extern "C" fn invalidate_with(this: Id, _: Sel, context: Id) {
    let view = get_id(this, VIEW);
    if view == 0 {
        return;
    }
    showing::forget_attributes(view);
    let counts_known = with(view, |state| {
        state.prepared = false;
        // A change under way has counted already.
        if counts_are_old(context) && state.transition.is_none() {
            state.counts = None;
        }
        state.counts.is_some()
    });
    let shift: Point = ask(context, "contentOffsetAdjustment");
    let growth: Size = ask(context, "contentSizeAdjustment");
    if counts_known && growth != Size::default() {
        let mut size: Size = ask(view, "contentSize");
        size.width += growth.width;
        size.height += growth.height;
        send_struct(view, "setContentSize:", size);
    }
    if shift != Point::default() {
        let mut offset: Point = ask(view, "contentOffset");
        offset.x += shift.x;
        offset.y += shift.y;
        send_struct(view, "setContentOffset:", offset);
    }
    runtime::send(view, "setNeedsLayout", &[]);
}

// ----- What a plain layout answers -----

extern "C" fn attributes_class(_: Class, _: Sel) -> Class {
    runtime::class_named("UICollectionViewLayoutAttributes")
}

extern "C" fn context_class(_: Class, _: Sel) -> Class {
    runtime::class_named("UICollectionViewLayoutInvalidationContext")
}

/// The attributes class of a layout.
pub(super) fn attributes_class_of(layout: Id) -> Class {
    let class = runtime::lock().class_of(layout);
    runtime::send(class, "layoutAttributesClass", &[])
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    get_id(this, VIEW)
}

extern "C" fn no_size(_: Id, _: Sel) -> Size {
    Size::default()
}

extern "C" fn none_in(_: Id, _: Sel, _: Rect) -> Id {
    0
}

extern "C" fn none_for(_: Id, _: Sel, _: Id) -> Id {
    0
}

extern "C" fn none_of(_: Id, _: Sel, _: Id, _: Id) -> Id {
    0
}

extern "C" fn stays_for(_: Id, _: Sel, _: Rect) -> bool {
    false
}

extern "C" fn context_for_bounds(this: Id, _: Sel, _: Rect) -> Id {
    new_context(this)
}

extern "C" fn stays_for_size(_: Id, _: Sel, _: Id, _: Id) -> bool {
    false
}

extern "C" fn context_for_size(this: Id, _: Sel, _: Id, original: Id) -> Id {
    let context = new_context(this);
    let element = attributes::element_of(original);
    let paths = paths_id([&element.path]);
    match element.category {
        super::Category::Cell => runtime::send(context, "invalidateItemsAtIndexPaths:", &[paths]),
        _ => runtime::send(
            context,
            "invalidateSupplementaryElementsOfKind:atIndexPaths:",
            &[string::hand_out(&element.kind), paths],
        ),
    };
    context
}

/// Where a scroll ends is up to the simpler question unless a game answers this one.
extern "C" fn same_target(this: Id, _: Sel, point: Point, _velocity: Point) -> Point {
    let _ = this;
    point
}

extern "C" fn same_point(_: Id, _: Sel, point: Point) -> Point {
    point
}

extern "C" fn left_to_right(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn no_flip(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn no_paths(_: Id, _: Sel, _kind: Id) -> Id {
    collections::array_autoreleased(&[])
}

// ----- Decoration views -----

/// How a layout's decoration views are made, by layout and kind.
static DECORATIONS: Mutex<Option<HashMap<(Id, String), Maker>>> = Mutex::new(None);

fn put_decoration(this: Id, kind: Id, maker: Option<Maker>) {
    let key = (this, string::get(kind));
    let mut all = DECORATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = all.get_or_insert_with(HashMap::new);
    match maker {
        Some(maker) => all.insert(key, maker),
        None => all.remove(&key),
    };
}

extern "C" fn register_class(this: Id, _: Sel, class: Class, kind: Id) {
    put_decoration(this, kind, (class != 0).then_some(Maker::Class(class)));
}

extern "C" fn register_nib(this: Id, _: Sel, nib: Id, kind: Id) {
    counted::retain(nib);
    put_decoration(this, kind, (nib != 0).then_some(Maker::Nib(nib)));
}

pub(super) fn decoration_maker(layout: Id, kind: &str) -> Option<Maker> {
    let all = DECORATIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let own = all
        .as_ref()
        .and_then(|all| all.get(&(layout, kind.to_string())).copied());
    own.or_else(|| super::compositional::own_decoration(kind))
}

// ----- Sizes that cells choose -----

/// Whether a layout cares which size the view for these attributes would like.
///
/// Our own layouts say so per element; a game's layout does by answering the question itself.
pub(super) fn asks_for_sizes(layout: Id, attributes: Id) -> bool {
    if let Some(answer) = super::flow::asks_for_size(layout, attributes) {
        return answer;
    }
    let message = "shouldInvalidateLayoutForPreferredLayoutAttributes:withOriginalAttributes:";
    let found = runtime::imp_for(layout, runtime::sel(message));
    found.is_some_and(|found| found != stays_for_size as usize)
}

/// Sizes that cells chose go along with their items.
pub(super) fn move_sizes(layout: Id, after: &dyn Fn(&Element) -> Option<Element>) {
    if super::flow::is_flow(layout) {
        super::flow::move_sizes(layout, after);
    } else if super::compositional::is_ours(layout) {
        super::compositional::move_sizes(layout, after);
    }
}

/// Hears which elements a pass is about to show.
pub(super) fn will_show(layout: Id, wanted: &[(Element, Id)], bounds: Rect) {
    super::compositional::showed(layout, wanted, bounds);
}

// ----- Appearing and disappearing -----

extern "C" fn first_of_item(this: Id, _: Sel, path: Id) -> Id {
    let path = path_of(path);
    let element = Element::beside(super::Category::Cell, "", path);
    updates::first_attributes(get_id(this, VIEW), &element)
}

extern "C" fn last_of_item(this: Id, _: Sel, path: Id) -> Id {
    let element = Element::beside(super::Category::Cell, "", path_of(path));
    updates::last_attributes(get_id(this, VIEW), &element)
}

fn beside(category: super::Category, kind: Id, path: Id) -> Element {
    Element::beside(category, &string::get(kind), path_of(path))
}

extern "C" fn first_beside(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = beside(super::Category::Supplementary, kind, path);
    updates::first_attributes(get_id(this, VIEW), &element)
}

extern "C" fn last_beside(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = beside(super::Category::Supplementary, kind, path);
    updates::last_attributes(get_id(this, VIEW), &element)
}

extern "C" fn first_decoration(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = beside(super::Category::Decoration, kind, path);
    updates::first_attributes(get_id(this, VIEW), &element)
}

extern "C" fn last_decoration(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = beside(super::Category::Decoration, kind, path);
    updates::last_attributes(get_id(this, VIEW), &element)
}

/// Runs work once the changes of now are drawn.
pub(super) fn soon(work: impl FnOnce() + Send + 'static) {
    later(work);
}
