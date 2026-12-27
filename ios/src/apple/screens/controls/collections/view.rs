//! `UICollectionView` itself: its settings, registering and taking views to use again, and what can be asked of it.
//!
//! Used by `super::register`. Uses `super::{calls, showing, state, choosing, layout}`, `controls::helpers`,
//! `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making and settings, its bounds, registering, taking a view, numbers and
//! elements, scrolling to an item, and asking the delegate.

use super::calls::{bounds_of, method, path_id, path_of, paths_id, tell};
use super::state::{forget, view_for, with, Maker};
use super::{attributes, layout, showing, Category, Element};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::{get_id, view_class, Insets};
use crate::apple::screens::controls::{clamp_content_offset, list_cells, scroll_to_offset};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const LAYOUT: &str = "collectionViewLayout";
/// How a cell's kind is called in the names views are registered under.
pub(super) const CELL_KIND: &str = "UICollectionElementKindCell";

const SETTINGS: &[Described] = &[Described {
    name: "UICollectionView",
    parent: "UIScrollView",
    properties: &[
        ("dataSource", Weak),
        ("prefetchDataSource", Weak),
        ("dragDelegate", Weak),
        ("dropDelegate", Weak),
        ("allowsSelection", Flag(true)),
        ("allowsMultipleSelection", Flag(false)),
        ("allowsSelectionDuringEditing", Flag(false)),
        ("allowsMultipleSelectionDuringEditing", Flag(false)),
        ("prefetchingEnabled", Flag(true)),
        ("dragInteractionEnabled", Flag(true)),
        ("remembersLastFocusedIndexPath", Flag(false)),
        ("selectionFollowsFocus", Flag(false)),
        ("allowsFocus", Flag(true)),
        ("allowsFocusDuringEditing", Flag(true)),
        ("springLoaded", Flag(false)),
        ("reorderingCadence", Whole(0)),
        ("selfSizingInvalidation", Whole(1)),
        ("backgroundView", Strong),
    ],
    ..BARE
}];

pub(super) fn register() {
    let class = view_class("UICollectionView", "UIScrollView");
    describe(SETTINGS);
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("initWithFrame:collectionViewLayout:", init_with_layout as usize),
            ("dealloc", dealloc as usize),
            ("collectionViewLayout", layout_now as usize),
            ("setDataSource:", set_data_source as usize),
            ("setBackgroundView:", set_background as usize),
            ("setBounds:", set_bounds as usize),
            ("setFrame:", set_frame as usize),
            ("layoutSubviews", lay_out as usize),
            ("registerClass:forCellWithReuseIdentifier:", register_cell as usize),
            ("registerNib:forCellWithReuseIdentifier:", register_cell_nib as usize),
            (
                "gamebridgeRegisterStoryboardPrototype:nib:externalObjects:",
                register_storyboard_nib as usize,
            ),
            (
                "registerClass:forSupplementaryViewOfKind:withReuseIdentifier:",
                register_beside as usize,
            ),
            (
                "registerNib:forSupplementaryViewOfKind:withReuseIdentifier:",
                register_beside_nib as usize,
            ),
            (
                "dequeueReusableCellWithReuseIdentifier:forIndexPath:",
                take_cell as usize,
            ),
            (
                "dequeueReusableSupplementaryViewOfKind:withReuseIdentifier:forIndexPath:",
                take_beside as usize,
            ),
            ("numberOfSections", number_of_sections as usize),
            ("numberOfItemsInSection:", items_in_section as usize),
            ("visibleCells", visible_cells as usize),
            ("indexPathsForVisibleItems", visible_paths as usize),
            ("visibleSupplementaryViewsOfKind:", visible_beside as usize),
            (
                "indexPathsForVisibleSupplementaryElementsOfKind:",
                visible_beside_paths as usize,
            ),
            ("cellForItemAtIndexPath:", cell_at as usize),
            ("supplementaryViewForElementKind:atIndexPath:", beside_at as usize),
            ("indexPathForCell:", path_for_view as usize),
            ("indexPathForSupplementaryView:", path_for_view as usize),
            ("indexPathForItemAtPoint:", path_at_point as usize),
            ("layoutAttributesForItemAtIndexPath:", attributes_at as usize),
            (
                "layoutAttributesForSupplementaryElementOfKind:atIndexPath:",
                attributes_beside as usize,
            ),
            (
                "scrollToItemAtIndexPath:atScrollPosition:animated:",
                scroll_to_item as usize,
            ),
        ],
    );
}

pub(super) fn layout_of(view: Id) -> Id {
    get_id(view, LAYOUT)
}

pub(super) fn source_of(view: Id) -> Id {
    runtime::send(view, "dataSource", &[])
}

pub(super) fn delegate_of(view: Id) -> Id {
    runtime::send(view, "delegate", &[])
}

// ----- Making and settings -----

fn init_scroll(this: Id, frame: Rect) -> Id {
    let class = runtime::class_named("UIScrollView");
    let selector = runtime::sel("initWithFrame:");
    let found = runtime::lock()
        .lookup(class, selector)
        .expect("UIScrollView initWithFrame:");
    let init: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(found) };
    let this = init(this, selector, frame);
    property_set(this, "clipsToBounds", 1);
    runtime::send(this, "setClipsToBounds:", &[1]);
    this
}

extern "C-unwind" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let class = runtime::class_named("UICollectionViewFlowLayout");
    let layout = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(layout);
    init_with_layout(this, 0, frame, layout)
}

extern "C-unwind" fn init_with_layout(this: Id, _: Sel, frame: Rect, layout: Id) -> Id {
    if layout == 0 {
        let reason = "UICollectionView must be initialized with a non-nil layout parameter";
        collections::raise_named("NSInvalidArgumentException", reason.into());
    }
    let this = init_scroll(this, frame);
    put_layout(this, layout);
    runtime::send(this, "setNeedsLayout", &[]);
    this
}

/// Makes `layout` the one that places everything; the one before no longer belongs to the view.
pub(super) fn put_layout(this: Id, layout: Id) {
    let old = layout_of(this);
    property_set_held(this, LAYOUT, layout);
    if old != 0 && old != layout {
        property_set(old, layout::VIEW, 0);
    }
    if layout != 0 {
        property_set(layout, layout::VIEW, this as u64);
    }
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let layout = layout_of(this);
    if layout != 0 {
        property_set(layout, layout::VIEW, 0);
    }
    forget(this);
    super::compositional::forget_view(this);
    let scroll = runtime::class_named("UIScrollView");
    let up = runtime::lock().lookup(scroll, selector);
    if let Some(up) = up {
        let up: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(up) };
        up(this, selector);
    }
}

extern "C" fn layout_now(this: Id, _: Sel) -> Id {
    layout_of(this)
}

/// Another data source means that everything has to be asked again.
extern "C" fn set_data_source(this: Id, _: Sel, source: Id) {
    if get_id(this, "dataSource") == source {
        return;
    }
    property_set(this, "dataSource", source as u64);
    showing::start_over(this);
}

extern "C" fn set_background(this: Id, _: Sel, background: Id) {
    let old = get_id(this, "backgroundView");
    if old == background {
        return;
    }
    if old != 0 {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(this, "backgroundView", background);
    if background != 0 {
        runtime::send(this, "insertSubview:atIndex:", &[background, 0]);
        runtime::send(this, "setNeedsLayout", &[]);
    }
}

// ----- Its bounds -----

/// Sends a message to what `UIScrollView` does for it.
fn scroll_method<Function: Copy>(name: &str) -> (Function, Sel) {
    let selector = runtime::sel(name);
    let class = runtime::class_named("UIScrollView");
    let found = runtime::lock().lookup(class, selector);
    let found = found.unwrap_or_else(|| panic!("UIScrollView {name}"));
    const { assert!(std::mem::size_of::<Function>() == std::mem::size_of::<usize>()) }
    (unsafe { std::mem::transmute_copy(&found) }, selector)
}

extern "C" fn set_bounds(this: Id, _: Sel, bounds: Rect) {
    let old = bounds_of(this);
    let animated = old.size != bounds.size
        && crate::apple::screens::views::in_animation()
        && layout_of(this) != 0
        && with(this, |state| state.prepared);
    showing::bounds_will_change(this, bounds);
    let (up, selector) = scroll_method::<extern "C" fn(Id, Sel, Rect)>("setBounds:");
    up(this, selector, bounds);
    if animated {
        let layout = layout_of(this);
        showing::settle(this);
        super::calls::with_rect(layout, "prepareForAnimatedBoundsChange:", old);
        let offset = point_from_delegate(
            this,
            "collectionView:targetContentOffsetForProposedContentOffset:",
            bounds_of(this).origin,
        );
        if offset != bounds_of(this).origin {
            crate::apple::graphics::layers::send_struct(this, "setContentOffset:", offset);
        }
        showing::refresh(this);
        runtime::send(layout, "finalizeAnimatedBoundsChange", &[]);
    }
}

extern "C" fn set_frame(this: Id, _: Sel, frame: Rect) {
    let old = bounds_of(this);
    let mut bounds = old;
    let size_changed = bounds.size != frame.size;
    let animated = size_changed
        && crate::apple::screens::views::in_animation()
        && layout_of(this) != 0
        && with(this, |state| state.prepared);
    if size_changed {
        bounds.size = frame.size;
        showing::bounds_will_change(this, bounds);
    }
    let (up, selector) = scroll_method::<extern "C" fn(Id, Sel, Rect)>("setFrame:");
    up(this, selector, frame);
    if animated {
        let layout = layout_of(this);
        showing::settle(this);
        super::calls::with_rect(layout, "prepareForAnimatedBoundsChange:", old);
        let offset = point_from_delegate(
            this,
            "collectionView:targetContentOffsetForProposedContentOffset:",
            bounds_of(this).origin,
        );
        if offset != bounds_of(this).origin {
            crate::apple::graphics::layers::send_struct(this, "setContentOffset:", offset);
        }
        showing::refresh(this);
        runtime::send(layout, "finalizeAnimatedBoundsChange", &[]);
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let (up, selector) = scroll_method::<extern "C" fn(Id, Sel)>("layoutSubviews");
    up(this, selector);
    let background = get_id(this, "backgroundView");
    if background != 0 {
        crate::apple::screens::controls::helpers::set_frame(background, bounds_of(this));
        runtime::send(this, "sendSubviewToBack:", &[background]);
    }
    showing::refresh(this);
    crate::apple::screens::controls::section_index::lay_out(this);
}

// ----- Registering -----

/// The name under which views of a kind are registered and kept.
pub(super) fn name_for(kind: &str, identifier: &str) -> String {
    format!("{kind}/{identifier}")
}

pub(super) fn put_maker(this: Id, name: String, maker: Option<Maker>) {
    if let Some(maker) = maker {
        for object in maker.holds() {
            counted::retain(object);
        }
    }
    let old = with(this, |state| match maker {
        Some(maker) => state.makers.insert(name, maker),
        None => state.makers.remove(&name),
    });
    if let Some(old) = old {
        for object in old.holds() {
            counted::release(object);
        }
    }
}

extern "C" fn register_storyboard_nib(this: Id, _: Sel, name: Id, nib: Id, externals: Id) {
    let maker = (nib != 0).then_some(Maker::StoryboardNib { nib, externals });
    put_maker(this, string::get(name), maker);
}

fn class_maker(class: Class) -> Option<Maker> {
    (class != 0).then_some(Maker::Class(class))
}

fn nib_maker(nib: Id) -> Option<Maker> {
    (nib != 0).then_some(Maker::Nib(nib))
}

extern "C" fn register_cell(this: Id, _: Sel, class: Class, identifier: Id) {
    let name = name_for(CELL_KIND, &string::get(identifier));
    put_maker(this, name, class_maker(class));
}

extern "C" fn register_cell_nib(this: Id, _: Sel, nib: Id, identifier: Id) {
    let name = name_for(CELL_KIND, &string::get(identifier));
    put_maker(this, name, nib_maker(nib));
}

extern "C" fn register_beside(this: Id, _: Sel, class: Class, kind: Id, identifier: Id) {
    let name = name_for(&string::get(kind), &string::get(identifier));
    put_maker(this, name, class_maker(class));
}

extern "C" fn register_beside_nib(this: Id, _: Sel, nib: Id, kind: Id, identifier: Id) {
    let name = name_for(&string::get(kind), &string::get(identifier));
    put_maker(this, name, nib_maker(nib));
}

// ----- Taking a view -----

extern "C-unwind" fn take_cell(this: Id, _: Sel, identifier: Id, path: Id) -> Id {
    take(this, CELL_KIND, &string::get(identifier), path)
}

extern "C-unwind" fn take_beside(this: Id, _: Sel, kind: Id, identifier: Id, path: Id) -> Id {
    take(this, &string::get(kind), &string::get(identifier), path)
}

/// A view to use again or a new one, with the attributes its element has already applied.
pub(super) fn take(this: Id, kind: &str, identifier: &str, path: Id) -> Id {
    let name = name_for(kind, identifier);
    let Some(maker) = with(this, |state| state.makers.get(&name).copied()) else {
        let reason = format!(
            "could not dequeue a view of kind: {kind} with identifier {identifier} - must register a nib or a class \
             for the identifier or connect a prototype cell in a storyboard"
        );
        collections::raise_named("NSInternalInconsistencyException", reason);
        return 0;
    };
    let path = path_of(path);
    let element = match kind == CELL_KIND {
        true => Element::cell(path.first().copied().unwrap_or(0), path.get(1).copied().unwrap_or(0)),
        false => Element::beside(Category::Supplementary, kind, path),
    };
    let making = with(this, |state| match &state.making {
        Some((wanted, attributes)) if *wanted == element => *attributes,
        _ => 0,
    });
    if let Some(view) = with(this, |state| state.same_view.take()).filter(|_| making != 0) {
        return view;
    }
    let attributes = match making {
        0 => showing::attributes_for(this, &element),
        attributes => attributes,
    };
    let view = showing::view_named(this, &name, maker, attributes);
    if view != 0 {
        property_set_held(view, "reuseIdentifier", string::hand_out(identifier));
        if attributes != 0 {
            showing::apply(view, attributes);
        }
        // The program asks a new cell for the usual look of a row in this list.
        if element.category == Category::Cell {
            list_cells::stands(view, this, &element.path);
        }
    }
    view
}

// ----- Numbers and elements -----

extern "C" fn number_of_sections(this: Id, _: Sel) -> usize {
    showing::counts(this).len()
}

extern "C" fn items_in_section(this: Id, _: Sel, section: usize) -> usize {
    showing::counts(this).get(section).copied().unwrap_or(0)
}

/// The views of cells, or of one kind beside them, that are on screen.
fn on_screen(this: Id, kind: Option<&str>) -> Vec<(Vec<usize>, Id)> {
    with(this, |state| {
        let is_wanted = |element: &Element| match kind {
            None => element.category == Category::Cell,
            Some(kind) => element.category == Category::Supplementary && element.kind == kind,
        };
        let shown = state.shown.iter().filter(|shown| is_wanted(&shown.element));
        shown.map(|shown| (shown.element.path.clone(), shown.view)).collect()
    })
}

fn views_id(shown: &[(Vec<usize>, Id)]) -> Id {
    let views: Vec<Id> = shown.iter().map(|(_, view)| *view).collect();
    collections::array_autoreleased(&views)
}

extern "C" fn visible_cells(this: Id, _: Sel) -> Id {
    views_id(&on_screen(this, None))
}

extern "C" fn visible_paths(this: Id, _: Sel) -> Id {
    paths_id(on_screen(this, None).iter().map(|(path, _)| path))
}

extern "C" fn visible_beside(this: Id, _: Sel, kind: Id) -> Id {
    views_id(&on_screen(this, Some(&string::get(kind))))
}

extern "C" fn visible_beside_paths(this: Id, _: Sel, kind: Id) -> Id {
    paths_id(on_screen(this, Some(&string::get(kind))).iter().map(|(path, _)| path))
}

extern "C" fn cell_at(this: Id, _: Sel, path: Id) -> Id {
    let path = path_of(path);
    let element = Element::beside(Category::Cell, "", path);
    view_for(this, &element)
}

extern "C" fn beside_at(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = Element::beside(Category::Supplementary, &string::get(kind), path_of(path));
    view_for(this, &element)
}

extern "C" fn path_for_view(this: Id, _: Sel, view: Id) -> Id {
    let path = with(this, |state| {
        let mut shown = state.shown.iter();
        shown
            .find(|shown| shown.view == view)
            .map(|shown| shown.element.path.clone())
    });
    path.map_or(0, |path| path_id(&path))
}

/// The item at a point of the content, the nearest one to the player if several lie there.
extern "C" fn path_at_point(this: Id, _: Sel, point: Point) -> Id {
    showing::item_at(this, point).map_or(0, |path| path_id(&path))
}

extern "C" fn attributes_at(this: Id, _: Sel, path: Id) -> Id {
    let element = Element::beside(Category::Cell, "", path_of(path));
    showing::attributes_for(this, &element)
}

extern "C" fn attributes_beside(this: Id, _: Sel, kind: Id, path: Id) -> Id {
    let element = Element::beside(Category::Supplementary, &string::get(kind), path_of(path));
    showing::attributes_for(this, &element)
}

// ----- Scrolling to an item -----

// `UICollectionViewScrollPosition`
const TOP: usize = 1;
const MIDDLE: usize = 1 << 1;
const BOTTOM: usize = 1 << 2;
const LEFT: usize = 1 << 3;
const CENTER: usize = 1 << 4;
const RIGHT: usize = 1 << 5;

/// Where one axis has to start so that a part of the content lies as asked; as little movement as needed otherwise.
fn start_for(part: (f64, f64), window: (f64, f64), insets: (f64, f64), wanted: [bool; 3]) -> f64 {
    let (start, long) = part;
    let (offset, size) = window;
    let (before, after) = insets;
    let first = start - before;
    let last = start + long - size + after;
    match wanted {
        [true, ..] => first,
        [_, true, _] => (first + last) / 2.0,
        [.., true] => last,
        _ if first < offset || long > size - before - after => first,
        _ if last > offset => last,
        _ => offset,
    }
}

extern "C" fn scroll_to_item(this: Id, _: Sel, path: Id, position: usize, animated: bool) {
    scroll_to(this, &path_of(path), position, animated);
}

pub(super) fn scroll_to(this: Id, path: &[usize], position: usize, animated: bool) {
    showing::settle(this);
    let element = Element::beside(Category::Cell, "", path.to_vec());
    let attributes = showing::attributes_for(this, &element);
    if attributes == 0 {
        return;
    }
    let frame = attributes::frame_of(attributes);
    let bounds = bounds_of(this);
    let inset: Insets = insets_of(this);
    let has = |flag: usize| position & flag != 0;
    let offset = Point {
        x: start_for(
            (frame.origin.x, frame.size.width),
            (bounds.origin.x, bounds.size.width),
            (inset.left, inset.right),
            [has(LEFT), has(CENTER), has(RIGHT)],
        ),
        y: start_for(
            (frame.origin.y, frame.size.height),
            (bounds.origin.y, bounds.size.height),
            (inset.top, inset.bottom),
            [has(TOP), has(MIDDLE), has(BOTTOM)],
        ),
    };
    scroll_to_offset(this, clamp_content_offset(this, offset), animated);
}

/// What the content keeps clear at each edge: the game's insets and those for bars.
pub(super) fn insets_of(view: Id) -> Insets {
    match runtime::responds(view, "adjustedContentInset") {
        true => ask(view, "adjustedContentInset"),
        false => ask(view, "contentInset"),
    }
}

/// Asks the delegate, as a scroll view's own messages do.
pub(super) fn tell_delegate(view: Id, message: &str, arguments: &[usize]) -> Option<usize> {
    let mut all = vec![view];
    all.extend_from_slice(arguments);
    tell(delegate_of(view), message, &all)
}

/// A method of the data source or delegate that answers a point.
pub(super) fn point_from_delegate(view: Id, message: &str, point: Point) -> Point {
    let delegate = delegate_of(view);
    if delegate == 0 || !runtime::responds(delegate, message) {
        return point;
    }
    method::<extern "C" fn(Id, Sel, Id, Point) -> Point>(delegate, message)
        .map_or(point, |(function, selector)| function(delegate, selector, view, point))
}

/// Has the data source fill a cell again without taking another one.
pub(super) fn reuse_in_place(this: Id, element: &Element, view: Id, attributes: Id, source: Id) {
    with(this, |state| {
        state.making = Some((element.clone(), attributes));
        state.same_view = Some(view);
    });
    let path = path_id(&element.path);
    tell(source, "collectionView:cellForItemAtIndexPath:", &[this, path]);
    with(this, |state| {
        state.making = None;
        state.same_view = None;
    });
}
