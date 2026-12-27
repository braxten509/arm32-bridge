//! Which views a collection view has on screen: asking the layout, bringing views and putting them away.
//!
//! Used by everything in `super`. Uses `super::{attributes, calls, layout, state, view}`, `controls::helpers`,
//! `core_data::collections`, `shared` and `apple_objects::runtime`.
//!
//! A pass prepares the layout, asks it for the attributes around what shows, lets views go that are out of
//! sight, brings the missing ones, and gives the others their new places.
//!
//! Main parts, in order: starting over and counts, asking the layout, the pass, bringing a view, putting it away,
//! new bounds, what is soon needed, and questions from outside.

use super::attributes::{self, element_of, frame_of};
use super::calls::{bounds_of, holds, meets, path_id, tell, with_rect};
use super::state::{with, Maker, Shown};
use super::telling::{tell_ended, tell_soon_needed, tell_will_show};
use super::view::{layout_of, source_of};
use super::{compositional, layout, reordering, Category, Element};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::drag_and_drop::{extra_cell, extra_rows};
use crate::apple::screens::controls::helpers::{get_id, set_frame};
use crate::apple::screens::controls::{list_cells, swipe_actions};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

/// The attributes a view was given last.
const APPLIED: &str = "collectionAttributes";
/// The collection view a view was made for.
pub(super) const OWNER: &str = "collectionOwner";
/// Under which name a view waits to be used again.
const NAME: &str = "collectionReuseName";
/// A cell that tells its own size may change the layout; this many times in one pass at most.
const MOST_PASSES: usize = 24;

// ----- Starting over and counts -----

/// Lets everything go and has the data source asked again at the next pass.
pub(super) fn start_over(this: Id) {
    let (shown, kept) = with(this, |state| {
        state.chosen.clear();
        state.highlighted = None;
        state.foretold.clear();
        state.changes.clear();
        (std::mem::take(&mut state.shown), std::mem::take(&mut state.kept))
    });
    for old in &shown {
        tell_ended(this, old);
    }
    for old in shown.into_iter().chain(kept) {
        store(this, old);
    }
    if layout_of(this) == 0 {
        with(this, |state| state.counts = None);
        return;
    }
    layout::invalidate_all(layout_of(this));
}

/// How many items each section has, asked once and remembered until the next change.
pub(super) fn counts(this: Id) -> Vec<usize> {
    let known = with(this, |state| match (&state.counts, state.asking_counts) {
        (Some(counts), _) => Some(counts.clone()),
        (None, true) => Some(Vec::new()),
        (None, false) => {
            state.asking_counts = true;
            None
        }
    });
    if let Some(counts) = known {
        return counts;
    }
    let counts = ask_counts(this);
    with(this, |state| {
        state.asking_counts = false;
        state.counts = Some(counts.clone());
    });
    counts
}

pub(super) fn ask_counts(this: Id) -> Vec<usize> {
    let source = source_of(this);
    if source == 0 {
        return Vec::new();
    }
    let sections = tell(source, "numberOfSectionsInCollectionView:", &[this]).unwrap_or(1);
    let items = |section: usize| tell(source, "collectionView:numberOfItemsInSection:", &[this, section]);
    let known = |section: usize| (items(section).unwrap_or(0) as isize).max(0) as usize;
    let count = |section: usize| known(section) + extra_rows::count(this, section);
    (0..(sections as isize).max(0) as usize).map(count).collect()
}

// ----- Asking the layout -----

/// Has the layout prepare itself if it has to, and takes over the size it needs.
pub(super) fn settle(this: Id) {
    let layout = layout_of(this);
    if layout == 0 || with(this, |state| std::mem::replace(&mut state.prepared, true)) {
        return;
    }
    runtime::send(layout, "prepareLayout", &[]);
    counts(this);
    take_size(this);
}

pub(super) fn take_size(this: Id) {
    let size: Size = ask(layout_of(this), "collectionViewContentSize");
    let now: Size = ask(this, "contentSize");
    if size != now {
        send_struct(this, "setContentSize:", size);
    }
}

/// Forgets the attributes the layout gave.
pub(super) fn forget_attributes(this: Id) {
    let old = with(this, |state| {
        state.asked.clear();
        std::mem::take(&mut state.known)
    });
    for attributes in old {
        counted::autorelease(attributes);
    }
}

/// The part to ask the layout for: whole screens around what shows, so that little scrolls need no new answer.
fn around(bounds: Rect) -> Rect {
    let along = |start: f64, long: f64| {
        if long <= 0.0 {
            return (start, long);
        }
        let first = (start / long).floor();
        let last = ((start + long) / long).ceil();
        (first * long, (last - first) * long)
    };
    let (left, wide) = along(bounds.origin.x, bounds.size.width);
    let (top, high) = along(bounds.origin.y, bounds.size.height);
    Rect::new(left, top, wide, high)
}

/// Makes sure the layout has answered for a part of the content.
fn learn(this: Id, bounds: Rect) {
    let wanted = with(this, |state| {
        match state.asked.iter().any(|asked| holds(*asked, bounds)) {
            true => None,
            false if state.asked.is_empty() => Some(bounds),
            false => Some(around(bounds)),
        }
    });
    let Some(wanted) = wanted else {
        return;
    };
    let list = with_rect(layout_of(this), "layoutAttributesForElementsInRect:", wanted);
    let new = if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    };
    let known: std::collections::HashSet<Element> = {
        let known = with(this, |state| state.known.clone());
        known.into_iter().map(element_of).collect()
    };
    let mut fresh = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for attributes in new {
        let element = element_of(attributes);
        if !known.contains(&element) && seen.insert(element) {
            fresh.push(counted::retain(attributes));
        }
    }
    with(this, |state| {
        state.asked.push(wanted);
        state.known.extend(fresh);
    });
}

/// The elements to show in `bounds` with their attributes: cells, then views beside them, then decoration.
pub(super) fn wanted_in(this: Id, bounds: Rect) -> Vec<(Element, Id)> {
    learn(this, bounds);
    let known = with(this, |state| state.known.clone());
    let mut wanted: Vec<(Element, Id)> = known
        .into_iter()
        .filter(|&attributes| meets(frame_of(attributes), bounds) && !attributes::hidden(attributes))
        .map(|attributes| (element_of(attributes), attributes))
        .collect();
    if with(this, |state| state.moving.is_some()) {
        for (element, attributes) in &mut wanted {
            *attributes = reordering::followed(this, element, *attributes);
        }
    }
    wanted.sort_by_key(|(element, _)| element.category);
    wanted
}

/// The attributes of one element, from what the layout told already or by asking it.
pub(super) fn attributes_for(this: Id, element: &Element) -> Id {
    let layout = layout_of(this);
    if layout == 0 {
        return 0;
    }
    settle(this);
    if element.category == Category::Cell {
        let counts = counts(this);
        let exists = match element.path[..] {
            [section, item] => counts.get(section).is_some_and(|&count| item < count),
            _ => false,
        };
        if !exists {
            return 0;
        }
    }
    let known = with(this, |state| state.known.clone());
    if let Some(found) = known.into_iter().find(|&found| element_of(found) == *element) {
        return found;
    }
    let path = path_id(&element.path);
    let kind = string::hand_out(&element.kind);
    match element.category {
        Category::Cell => runtime::send(layout, "layoutAttributesForItemAtIndexPath:", &[path]),
        Category::Supplementary => runtime::send(
            layout,
            "layoutAttributesForSupplementaryViewOfKind:atIndexPath:",
            &[kind, path],
        ),
        Category::Decoration => runtime::send(
            layout,
            "layoutAttributesForDecorationViewOfKind:atIndexPath:",
            &[kind, path],
        ),
    }
}

// ----- The pass -----

/// Brings the screen up to date; does nothing while a pass is under way.
pub(super) fn refresh(this: Id) {
    if layout_of(this) == 0 || with(this, |state| std::mem::replace(&mut state.refreshing, true)) {
        return;
    }
    let mut passes = 0;
    while pass(this) && passes < MOST_PASSES {
        passes += 1;
    }
    let bounds = bounds_of(this);
    let old = with(this, |state| {
        state.refreshing = false;
        state.last_bounds.replace(bounds)
    });
    tell_soon_needed(this, old.unwrap_or(bounds), bounds);
}

/// One go at it; whether a view's own size changed the layout, so that it takes another.
fn pass(this: Id) -> bool {
    settle(this);
    let bounds = bounds_of(this);
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return false;
    }
    compositional::arrange(this, counts(this).len());
    let wanted = wanted_in(this, bounds);
    layout::will_show(layout_of(this), &wanted, bounds);
    place(this, &wanted)
}

/// Shows exactly these elements; whether one of them asked for another size.
fn place(this: Id, wanted: &[(Element, Id)]) -> bool {
    let stays = |shown: &Shown| wanted.iter().any(|(element, _)| *element == shown.element);
    let gone: Vec<Shown> = with(this, |state| {
        let (left, gone) = std::mem::take(&mut state.shown)
            .into_iter()
            .partition(|shown| stays(shown));
        state.shown = left;
        gone
    });
    for old in &gone {
        tell_ended(this, old);
    }
    let missing: Vec<&(Element, Id)> = wanted
        .iter()
        .filter(|(element, _)| super::state::view_for(this, element) == 0)
        .collect();
    let mut brought = Vec::new();
    for (element, attributes) in missing {
        if let Some(shown) = bring(this, element, *attributes) {
            brought.push(shown);
        }
    }
    put_away(this, gone);
    for (element, attributes) in wanted {
        renew(this, element, *attributes);
    }
    let mut changed = false;
    for shown in brought {
        changed |= own_size(this, &shown);
    }
    changed
}

/// Gives a view that is on screen the attributes its element has now.
pub(super) fn renew(this: Id, element: &Element, attributes: Id) {
    let old = with(this, |state| {
        let shown = state.shown.iter_mut().find(|shown| shown.element == *element)?;
        let old = std::mem::replace(&mut shown.attributes, attributes);
        Some((shown.view, old))
    });
    let Some((view, old)) = old else {
        return;
    };
    counted::retain(attributes);
    counted::release(old);
    apply(view, attributes);
    if element.category == Category::Cell {
        list_cells::stands(view, this, &element.path);
    }
}

/// Has a view take on attributes, unless it has the same already.
pub(super) fn apply(view: Id, attributes: Id) {
    let old = get_id(view, APPLIED);
    if old != 0 && attributes::equal(old, attributes) {
        // One that waited to be used again was hidden meanwhile.
        runtime::send(view, "setHidden:", &[usize::from(attributes::hidden(attributes))]);
        return;
    }
    apply_again(view, attributes);
}

/// Has a view take on attributes even if it has the same already, as each step of a change does.
pub(super) fn apply_again(view: Id, attributes: Id) {
    let copy = runtime::send(attributes, "copy", &[]);
    property_set_object(view, APPLIED, copy);
    counted::release(copy);
    let element = element_of(attributes);
    let owner = get_id(view, OWNER);
    let room = room_of(owner, &element, attributes);
    let shift = room.as_ref().map_or(Point::default(), |room| room.shift);
    attributes::apply(attributes, view, shift);
    if runtime::responds(view, "applyLayoutAttributes:") {
        runtime::send(view, "applyLayoutAttributes:", &[attributes]);
    }
}

/// The scroll view inside the collection view that holds an element, if its section scrolls by itself.
fn room_of(this: Id, element: &Element, attributes: Id) -> Option<compositional::Room> {
    match element.path.first() {
        Some(&section) if this != 0 && attributes::is_inner(attributes) => compositional::room_for(this, section),
        _ => None,
    }
}

/// Asks a view for the size it would like; whether that changed the layout.
fn own_size(this: Id, shown: &Shown) -> bool {
    let layout = layout_of(this);
    let message = "preferredLayoutAttributesFittingAttributes:";
    if shown.element.category == Category::Decoration || !runtime::responds(shown.view, message) {
        return false;
    }
    let original = shown.attributes;
    if !layout::asks_for_sizes(layout, original) {
        return false;
    }
    let mine = counted::autorelease(runtime::send(original, "copy", &[]));
    let preferred = runtime::send(shown.view, message, &[mine]);
    if preferred == 0 || attributes::equal(preferred, original) {
        return false;
    }
    let arguments = [preferred, original];
    let should = "shouldInvalidateLayoutForPreferredLayoutAttributes:withOriginalAttributes:";
    if runtime::send(layout, should, &arguments) & 0xFF == 0 {
        return false;
    }
    let context = "invalidationContextForPreferredLayoutAttributes:withOriginalAttributes:";
    let context = runtime::send(layout, context, &arguments);
    runtime::send(layout, "invalidateLayoutWithContext:", &[context]);
    true
}

// ----- Bringing a view -----

/// Finds or makes the view for an element that comes on screen.
pub(super) fn bring(this: Id, element: &Element, attributes: Id) -> Option<Shown> {
    let kept = with(this, |state| {
        let place = state.kept.iter().position(|shown| shown.element == *element)?;
        Some(state.kept.remove(place))
    });
    let view = match kept {
        Some(kept) => {
            counted::release(kept.attributes);
            counted::autorelease(kept.view)
        }
        None => ask_view(this, element, attributes),
    };
    if view == 0 {
        return None;
    }
    let shown = Shown {
        element: element.clone(),
        view: counted::retain(view),
        attributes: counted::retain(attributes),
    };
    apply(view, attributes);
    add_in_order(this, view, attributes);
    if element.category == Category::Cell {
        super::choosing::mark(this, &element.path, view);
    }
    with(this, |state| state.shown.push(shown.clone()));
    tell_will_show(this, &shown);
    Some(shown)
}

/// Has the data source, or for decoration the layout, give a view.
fn ask_view(this: Id, element: &Element, attributes: Id) -> Id {
    with(this, |state| state.making = Some((element.clone(), attributes)));
    let place = match element.category {
        Category::Cell => reordering::place_in_source(this, &element.path),
        _ => Ok(element.path.clone()),
    };
    let path = place.as_ref().map_or(0, |place| path_id(place));
    let source = source_of(this);
    let view = match element.category {
        Category::Cell if place.is_err() => {
            let frame = ask(attributes, "frame");
            place.err().map(|row| extra_cell(this, row, frame))
        }
        Category::Cell => tell(source, "collectionView:cellForItemAtIndexPath:", &[this, path]),
        Category::Supplementary => {
            let kind = string::hand_out(&element.kind);
            let message = "collectionView:viewForSupplementaryElementOfKind:atIndexPath:";
            tell(source, message, &[this, kind, path])
        }
        Category::Decoration => {
            let maker = layout::decoration_maker(layout_of(this), &element.kind);
            let name = super::view::name_for(&element.kind, "");
            maker.map(|maker| view_named(this, &name, maker, attributes))
        }
    };
    with(this, |state| state.making = None);
    let view = view.unwrap_or(0);
    if view == 0 {
        crate::log!("a collection view got no view for {element:?}");
    }
    view
}

/// A waiting view of this name, made ready to be used again, or a new one.
pub(super) fn view_named(this: Id, name: &str, maker: Maker, attributes: Id) -> Id {
    let waiting = with(this, |state| state.waiting.get_mut(name).and_then(Vec::pop));
    if let Some(view) = waiting {
        counted::autorelease(view);
        swipe_actions::reset(view);
        runtime::send(view, "prepareForReuse", &[]);
        return view;
    }
    let size = match attributes {
        0 => Size {
            width: 50.0,
            height: 50.0,
        },
        attributes => ask(attributes, "size"),
    };
    let bounds = Rect {
        origin: Point::default(),
        size,
    };
    let view = match maker {
        Maker::Class(class) => {
            let made = runtime::send(class, "alloc", &[]);
            counted::autorelease(crate::apple::screens::controls::helpers::call_rect(
                made,
                "initWithFrame:",
                bounds,
            ))
        }
        Maker::Nib(_) | Maker::StoryboardNib { .. } => {
            let [nib, externals] = maker.holds();
            let options = if externals == 0 {
                0
            } else {
                collections::dictionary_from(&[(string::hand_out("UINibExternalObjects"), externals)])
            };
            let list = runtime::send(nib, "instantiateWithOwner:options:", &[0, options]);
            counted::release(options);
            let reusable = runtime::class_named("UICollectionReusableView");
            let mut made = collections::array_items(list).into_iter();
            let view = made.find(|&made| runtime::is_kind_of(made, reusable)).unwrap_or(0);
            if view != 0 {
                set_frame(view, bounds);
            }
            view
        }
    };
    if view != 0 {
        property_set(view, OWNER, this as u64);
        let name = string::make(name);
        property_set_object(view, NAME, name);
        counted::release(name);
    }
    view
}

/// Puts a view among the others below those with a higher place in depth, and above what else is there.
fn add_in_order(this: Id, view: Id, attributes: Id) {
    let depth = |attributes: Id| runtime::send(attributes, "zIndex", &[]) as isize;
    let mine = depth(attributes);
    let shown = with(this, |state| state.shown.clone());
    let holder = room_of(this, &element_of(attributes), attributes).map_or(this, |room| room.view);
    let above: Vec<Id> = shown
        .iter()
        .filter(|shown| depth(shown.attributes) > mine)
        .map(|shown| shown.view)
        .collect();
    let subviews = collections::array_items(runtime::send(holder, "subviews", &[]));
    match subviews.iter().find(|view| above.contains(view)) {
        Some(&next) => runtime::send(holder, "insertSubview:belowSubview:", &[view, next]),
        None if runtime::send(view, "superview", &[]) == holder => 0,
        None => runtime::send(holder, "addSubview:", &[view]),
    };
}

// ----- Putting a view away -----

/// Views that just left wait with what they show; those that left before may be used for something else now.
fn put_away(this: Id, gone: Vec<Shown>) {
    if gone.is_empty() {
        return;
    }
    let keeps = runtime::send(this, "isPrefetchingEnabled", &[]) & 0xFF != 0;
    let (keep, give): (Vec<Shown>, Vec<Shown>) = gone
        .into_iter()
        .partition(|shown| keeps && shown.element.category == Category::Cell);
    for shown in &keep {
        runtime::send(shown.view, "setHidden:", &[1]);
    }
    let before = with(this, |state| std::mem::replace(&mut state.kept, keep));
    for shown in before.into_iter().chain(give) {
        store(this, shown);
    }
}

/// Forgets what kept views show, as it may be old.
pub(super) fn forget_kept(this: Id) {
    let kept = with(this, |state| std::mem::take(&mut state.kept));
    for shown in kept {
        store(this, shown);
    }
}

/// Keeps a view for another element. One that nobody registered goes away.
pub(super) fn store(this: Id, shown: Shown) {
    counted::release(shown.attributes);
    let name = get_id(shown.view, NAME);
    if name == 0 {
        runtime::send(shown.view, "removeFromSuperview", &[]);
        counted::release(shown.view);
        return;
    }
    runtime::send(shown.view, "setHidden:", &[1]);
    let name = string::get(name);
    with(this, |state| state.waiting.entry(name).or_default().push(shown.view));
}

// ----- New bounds -----

/// Asks the layout whether other bounds change where things go.
pub(super) fn bounds_will_change(this: Id, bounds: Rect) {
    let layout = layout_of(this);
    if layout == 0 || bounds == bounds_of(this) || !with(this, |state| state.prepared) {
        return;
    }
    if with_rect(layout, "shouldInvalidateLayoutForBoundsChange:", bounds) & 0xFF == 0 {
        return;
    }
    let context = with_rect(layout, "invalidationContextForBoundsChange:", bounds);
    runtime::send(layout, "invalidateLayoutWithContext:", &[context]);
}

// ----- Questions from outside -----

/// The path of the item at a point of the content.
pub(super) fn item_at(this: Id, point: Point) -> Option<Vec<usize>> {
    settle(this);
    let spot = Rect::new(point.x, point.y, f64::MIN_POSITIVE, f64::MIN_POSITIVE);
    let holds_point = |frame: Rect| {
        point.x >= frame.origin.x
            && point.y >= frame.origin.y
            && point.x < frame.origin.x + frame.size.width
            && point.y < frame.origin.y + frame.size.height
    };
    learn(this, around_point(bounds_of(this), spot));
    let known = with(this, |state| state.known.clone());
    known
        .into_iter()
        .filter(|&attributes| holds_point(frame_of(attributes)))
        .map(|attributes| {
            (
                runtime::send(attributes, "zIndex", &[]) as isize,
                element_of(attributes),
            )
        })
        .filter(|(_, element)| element.category == Category::Cell)
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, element)| element.path)
}

/// What shows, or for a point elsewhere a screen's worth around that.
fn around_point(bounds: Rect, spot: Rect) -> Rect {
    if holds(bounds, spot) {
        return bounds;
    }
    Rect {
        origin: spot.origin,
        size: bounds.size,
    }
}
