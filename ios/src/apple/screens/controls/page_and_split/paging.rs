//! `UIPageViewController`: pages turned by swiping, by tapping a book's edges, or by the program.
//!
//! Used by `super`. Uses `super::{adopt, abandon, curling}`, `controls::helpers`, `core_data`,
//! `apple_system::mach`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! A paging scroll view holds the page before, the pages shown and the page after, and is centered again once
//! a turn ends. A book turns by `curling` instead.
//!
//! Main parts, in order: `register`, settings, the pages, arranging them, turning by finger, and turning by
//! the program.

use super::{abandon, adopt, curling, load_container_view};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    call_block_later, frame_of, get_id, new_view_named, send_point, set_frame, tell, OBJECT_INSTANCE_SIZE,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const CLASS: &str = "UIPageViewController";
const INDICATOR_HEIGHT: f64 = 37.0;
/// `UIPageViewControllerTransitionStylePageCurl` and the vertical orientation.
const CURL: isize = 0;
const VERTICAL: isize = 1;
/// `UIPageViewControllerSpineLocation`.
const SPINE_MIN: isize = 1;
const SPINE_MID: isize = 2;
/// `UIPageViewControllerNavigationDirectionForward`.
const FORWARD: isize = 0;
const BEFORE: &str = "pageViewController:viewControllerBeforeViewController:";
const AFTER: &str = "pageViewController:viewControllerAfterViewController:";

pub(super) fn register() {
    let pages = define_class(CLASS, "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        pages,
        &[
            ("initWithTransitionStyle:navigationOrientation:options:", init as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("dataSource", data_source as usize),
            ("setDataSource:", set_data_source as usize),
            ("transitionStyle", style as usize),
            ("navigationOrientation", orientation as usize),
            ("spineLocation", spine as usize),
            ("isDoubleSided", double_sided as usize),
            ("doubleSided", double_sided as usize),
            ("setDoubleSided:", set_double_sided as usize),
            ("viewControllers", view_controllers as usize),
            (
                "setViewControllers:direction:animated:completion:",
                set_controllers as usize,
            ),
            ("gestureRecognizers", gestures as usize),
            ("loadView", load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("scrollViewDidScroll:", scrolled as usize),
            ("scrollViewDidEndDragging:willDecelerate:", drag_ended as usize),
            ("scrollViewDidEndDecelerating:", came_to_rest as usize),
            ("scrollViewDidEndScrollingAnimation:", came_to_rest as usize),
        ],
    );
    curling::register(pages);
}

// ----- Settings -----

fn number_in(options: Id, key: &str) -> Option<Id> {
    if options == 0 {
        return None;
    }
    let value = runtime::send(options, "objectForKey:", &[string::hand_out(key)]);
    (value != 0).then_some(value)
}

extern "C" fn init(this: Id, _: Sel, style: isize, orientation: isize, options: Id) -> Id {
    property_set(this, "transitionStyle", style as u64);
    property_set(this, "navigationOrientation", orientation as u64);
    let spine = number_in(options, "UIPageViewControllerOptionSpineLocationKey")
        .map_or(SPINE_MIN, |value| runtime::send(value, "integerValue", &[]) as isize);
    property_set(this, "spineLocation", spine as u64);
    if let Some(value) = number_in(options, "UIPageViewControllerOptionInterPageSpacingKey") {
        let spacing: f64 = ask(value, "doubleValue");
        property_set(this, "spacing", spacing.to_bits());
    }
    this
}

/// A storyboard's page controller keeps the way it turns, on top of what any controller reads.
extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let parent = runtime::class_named("UIViewController");
    let above = runtime::lock().lookup(parent, selector);
    let made = match above {
        Some(above) => {
            // SAFETY: `-[UIViewController initWithCoder:]`.
            let read: extern "C" fn(Id, Sel, Id) -> Id = unsafe { std::mem::transmute(above) };
            read(this, selector, coder)
        }
        None => this,
    };
    for (stored, key) in [
        ("transitionStyle", "UIPageViewControllerTransitionStyle"),
        ("navigationOrientation", "UIPageViewControllerNavigationOrientation"),
        ("spineLocation", "UIPageViewControllerSpineLocation"),
        ("doubleSided", "UIPageViewControllerDoubleSided"),
    ] {
        let name = string::hand_out(key);
        if made != 0 && runtime::send(coder, "containsValueForKey:", &[name]) & 0xFF != 0 {
            let value = runtime::send(coder, "decodeIntegerForKey:", &[name]);
            property_set(made, stored, value as u64);
        }
    }
    made
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn data_source(this: Id, _: Sel) -> Id {
    get_id(this, "dataSource")
}

/// A new source is asked afresh about the neighbors.
extern "C" fn set_data_source(this: Id, _: Sel, value: Id) {
    property_set(this, "dataSource", value as u64);
    forget_neighbors(this);
    arrange(this);
}

extern "C" fn style(this: Id, _: Sel) -> isize {
    property_get(this, "transitionStyle").unwrap_or(0) as isize
}

extern "C" fn orientation(this: Id, _: Sel) -> isize {
    property_get(this, "navigationOrientation").unwrap_or(0) as isize
}

extern "C" fn spine(this: Id, _: Sel) -> isize {
    property_get(this, "spineLocation").map_or(SPINE_MIN, |value| value as isize)
}

extern "C" fn double_sided(this: Id, _: Sel) -> bool {
    property_get(this, "doubleSided").is_some_and(|value| value != 0) || spine(this, 0) == SPINE_MID
}

extern "C" fn set_double_sided(this: Id, _: Sel, value: bool) {
    property_set(this, "doubleSided", value.into());
}

extern "C" fn gestures(this: Id, _: Sel) -> Id {
    let mut list = Vec::new();
    if style(this, 0) == CURL {
        runtime::send(this, "view", &[]);
        list.push(get_id(this, "tap"));
        list.push(get_id(this, "curlPan"));
    }
    list.retain(|&gesture| gesture != 0);
    collections::array_autoreleased(&list)
}

// ----- The pages -----

pub(super) fn shown(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "viewControllers"))
}

extern "C" fn view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&shown(this))
}

pub(super) fn store(this: Id, key: &'static str, list: &[Id]) {
    let array = collections::array_from(list);
    property_set_object(this, key, array);
    counted::release(array);
}

fn forget_neighbors(this: Id) {
    for key in ["before", "after"] {
        for page in collections::array_items(get_id(this, key)) {
            abandon(this, page);
        }
        property_set_object(this, key, 0);
    }
    property_set(this, "asked", 0);
}

/// The pages a data source puts on one side, as many as are shown at once.
fn asked_group(this: Id, message: &str) -> Vec<Id> {
    let source = get_id(this, "dataSource");
    let shown = shown(this);
    let before = message == BEFORE;
    let mut from = if before { shown.first() } else { shown.last() }.copied().unwrap_or(0);
    let mut group = Vec::new();
    while from != 0 && group.len() < shown.len() {
        from = tell(source, message, &[this, from]).unwrap_or(0);
        if from != 0 {
            group.push(from);
        }
    }
    if before {
        group.reverse();
    }
    if group.len() < shown.len() {
        group.clear();
    }
    group
}

pub(super) fn neighbors(this: Id) -> (Vec<Id>, Vec<Id>) {
    if property_get(this, "asked") != Some(1) && !shown(this).is_empty() {
        property_set(this, "asked", 1);
        store(this, "before", &asked_group(this, BEFORE));
        store(this, "after", &asked_group(this, AFTER));
    }
    (
        collections::array_items(get_id(this, "before")),
        collections::array_items(get_id(this, "after")),
    )
}

// ----- Arranging them -----

extern "C" fn load(this: Id, _: Sel) {
    load_container_view(this);
    let view = runtime::send(this, "view", &[]);
    let scroll = new_view_named("UIScrollView", frame_of(view));
    runtime::send(scroll, "setPagingEnabled:", &[1]);
    runtime::send(scroll, "setShowsHorizontalScrollIndicator:", &[0]);
    runtime::send(scroll, "setShowsVerticalScrollIndicator:", &[0]);
    runtime::send(scroll, "setDelegate:", &[this]);
    runtime::send(view, "addSubview:", &[scroll]);
    property_set(this, "scroll", scroll as u64);
    counted::release(scroll);
    if style(this, 0) == CURL {
        // A book turns by the curl, not by scrolling.
        runtime::send(scroll, "setScrollEnabled:", &[0]);
        curling::prepare(this, view);
    }
    arrange(this);
}

pub(super) fn is_vertical(this: Id) -> bool {
    orientation(this, 0) == VERTICAL
}

/// How far the scroll view moves for one turn.
fn step(this: Id) -> f64 {
    let size = frame_of(get_id(this, "scroll")).size;
    if is_vertical(this) {
        size.height
    } else {
        size.width
    }
}

fn offset_along(this: Id) -> f64 {
    let offset: Point = ask(get_id(this, "scroll"), "contentOffset");
    if is_vertical(this) {
        offset.y
    } else {
        offset.x
    }
}

fn point_along(this: Id, along: f64) -> Point {
    if is_vertical(this) {
        Point { x: 0.0, y: along }
    } else {
        Point { x: along, y: 0.0 }
    }
}

/// The page dots a data source asks for by saying how many pages there are.
fn indicator(this: Id, bounds: Size) -> f64 {
    let source = get_id(this, "dataSource");
    let count = if style(this, 0) == CURL {
        0
    } else {
        tell(source, "presentationCountForPageViewController:", &[this]).unwrap_or(0) as isize
    };
    let mut dots = get_id(this, "dots");
    if count <= 0 {
        if dots != 0 {
            runtime::send(dots, "removeFromSuperview", &[]);
            property_set(this, "dots", 0);
        }
        return 0.0;
    }
    if dots == 0 {
        dots = new_view_named("UIPageControl", Rect::default());
        runtime::send(dots, "setUserInteractionEnabled:", &[0]);
        runtime::send(runtime::send(this, "view", &[]), "addSubview:", &[dots]);
        property_set(this, "dots", dots as u64);
        counted::release(dots);
        let index = tell(source, "presentationIndexForPageViewController:", &[this]).unwrap_or(0);
        runtime::send(dots, "setNumberOfPages:", &[count as usize]);
        runtime::send(dots, "setCurrentPage:", &[index]);
    } else {
        runtime::send(dots, "setNumberOfPages:", &[count as usize]);
    }
    let top = bounds.height - INDICATOR_HEIGHT;
    set_frame(dots, Rect::new(0.0, top, bounds.width, INDICATOR_HEIGHT));
    INDICATOR_HEIGHT
}

/// Updates the page indicator's selected dot from the data source after programmatic page changes.
fn refresh_dots_index(this: Id) {
    let dots = get_id(this, "dots");
    if dots == 0 {
        return;
    }
    let source = get_id(this, "dataSource");
    if let Some(index) = tell(source, "presentationIndexForPageViewController:", &[this]) {
        runtime::send(dots, "setCurrentPage:", &[index]);
    }
}

/// Lays the pages before, shown and after along the scroll view, with the shown ones in view.
pub(super) fn arrange(this: Id) {
    let scroll = get_id(this, "scroll");
    if scroll == 0 {
        return;
    }
    let bounds = frame_of(runtime::send(this, "view", &[])).size;
    let below = indicator(this, bounds);
    let room = Size {
        width: bounds.width,
        height: (bounds.height - below).max(0.0),
    };
    let spacing = property_get(this, "spacing").map_or(0.0, f64::from_bits);
    let vertical = is_vertical(this);
    let (across, down) = if vertical { (0.0, spacing) } else { (spacing, 0.0) };
    set_frame(
        scroll,
        Rect::new(-across / 2.0, -down / 2.0, room.width + across, room.height + down),
    );
    let (before, after) = neighbors(this);
    let groups: Vec<Vec<Id>> = [before, shown(this), after]
        .into_iter()
        .filter(|group| !group.is_empty())
        .collect();
    let has_before = !collections::array_items(get_id(this, "before")).is_empty();
    let step = step(this);
    for (index, group) in groups.iter().enumerate() {
        let each = room.width / group.len().max(1) as f64;
        for (place, &page) in group.iter().enumerate() {
            adopt(this, page);
            let view = runtime::send(page, "view", &[]);
            let along = index as f64 * step;
            let (left, top) = if vertical {
                (place as f64 * each, along + down / 2.0)
            } else {
                (along + across / 2.0 + place as f64 * each, 0.0)
            };
            set_frame(view, Rect::new(left, top, each, room.height));
            runtime::send(scroll, "addSubview:", &[view]);
        }
    }
    let long = groups.len() as f64 * step;
    let content = if vertical {
        Size {
            width: room.width,
            height: long,
        }
    } else {
        Size {
            width: long,
            height: room.height,
        }
    };
    send_struct(scroll, "setContentSize:", content);
    send_point(
        scroll,
        "setContentOffset:",
        point_along(this, if has_before { step } else { 0.0 }),
    );
}

/// The book's spine may change as the screen turns; the delegate says where it goes.
fn ask_spine(this: Id) {
    let delegate = get_id(this, "delegate");
    let message = "pageViewController:spineLocationForInterfaceOrientation:";
    if style(this, 0) != CURL || delegate == 0 || !runtime::responds(delegate, message) {
        return;
    }
    let size = frame_of(runtime::send(this, "view", &[])).size;
    // `UIInterfaceOrientationPortrait` and `LandscapeRight`.
    let turned: u64 = if size.width > size.height { 3 } else { 1 };
    if property_get(this, "spineAsked") != Some(turned) {
        property_set(this, "spineAsked", turned);
        let location = runtime::send(delegate, message, &[this, turned as usize]);
        property_set(this, "spineLocation", location as u64);
    }
}

extern "C" fn will_layout(this: Id, _: Sel) {
    ask_spine(this);
    if property_get(this, "turning") != Some(1) {
        arrange(this);
    }
}

// ----- Turning by finger -----

/// Tells the delegate which pages a drag is bringing in, once for each drag.
extern "C" fn scrolled(this: Id, _: Sel, scroll: Id) {
    let by_finger = runtime::send(scroll, "isDragging", &[]) & 0xFF != 0;
    if !by_finger || property_get(this, "turning") == Some(1) {
        return;
    }
    let (before, after) = neighbors(this);
    let rest = if before.is_empty() { 0.0 } else { step(this) };
    let moved = offset_along(this) - rest;
    let coming = if moved > 0.0 { after } else { before };
    if moved != 0.0 && !coming.is_empty() {
        property_set(this, "turning", 1);
        let list = collections::array_autoreleased(&coming);
        let message = "pageViewController:willTransitionToViewControllers:";
        tell(get_id(this, "delegate"), message, &[this, list]);
    }
}

extern "C" fn drag_ended(this: Id, _: Sel, _scroll: Id, decelerate: bool) {
    if !decelerate {
        settle(this);
    }
}

extern "C" fn came_to_rest(this: Id, _: Sel, _scroll: Id) {
    if property_get(this, "programmed") == Some(1) {
        finish_programmed(this);
    } else {
        settle(this);
    }
}

fn move_dots(this: Id, by: isize) {
    let dots = get_id(this, "dots");
    if dots != 0 {
        let page = runtime::send(dots, "currentPage", &[]) as isize + by;
        runtime::send(dots, "setCurrentPage:", &[page.max(0) as usize]);
    }
}

/// Makes the pages now in view the shown ones, and reports how the drag ended.
fn settle(this: Id) {
    let turning = property_get(this, "turning") == Some(1);
    property_set(this, "turning", 0);
    let (before, after) = neighbors(this);
    let step = step(this).max(1.0);
    let rest = if before.is_empty() { 0.0 } else { step };
    let turns = ((offset_along(this) - rest) / step).round() as isize;
    let coming = match turns {
        ..0 => before,
        0 => Vec::new(),
        _ => after,
    };
    if coming.is_empty() {
        if turning {
            report(this, &shown(this), false);
        }
        return;
    }
    let previous = shown(this);
    // Everything on screen until now that is not a shown page after the turn.
    let (old_before, old_after) = neighbors(this);
    let leaving: Vec<Id> = [&previous, &old_before, &old_after]
        .into_iter()
        .flatten()
        .copied()
        .filter(|page| !coming.contains(page))
        .collect();
    store(this, "viewControllers", &coming);
    move_dots(this, turns.signum());
    // The page that left is asked for again as the new neighbor, so it is not thrown away here.
    property_set_object(this, "before", 0);
    property_set_object(this, "after", 0);
    property_set(this, "asked", 0);
    report(this, &previous, true);
    let (before, after) = neighbors(this);
    for page in leaving {
        if !before.contains(&page) && !after.contains(&page) {
            abandon(this, page);
        }
    }
    arrange(this);
}

pub(super) fn report(this: Id, previous: &[Id], completed: bool) {
    let list = collections::array_autoreleased(previous);
    let message = "pageViewController:didFinishAnimating:previousViewControllers:transitionCompleted:";
    tell(
        get_id(this, "delegate"),
        message,
        &[this, 1, list, usize::from(completed)],
    );
}

fn scroll_to(this: Id, along: f64) {
    let scroll = get_id(this, "scroll");
    let selector = runtime::sel("setContentOffset:animated:");
    if let Some(imp) = runtime::imp_for(scroll, selector) {
        // SAFETY: `-[UIScrollView setContentOffset:animated:]`.
        let go: extern "C" fn(Id, Sel, Point, bool) = unsafe { std::mem::transmute(imp) };
        go(scroll, selector, point_along(this, along), true);
    }
}

// ----- Turning by the program -----

extern "C" fn set_controllers(this: Id, _: Sel, list: Id, direction: isize, animated: bool, completion: usize) {
    let coming = collections::array_items(list);
    curling::finish(this, true);
    if property_get(this, "programmed") == Some(1) {
        finish_programmed(this);
    }
    let previous = shown(this);
    let scroll = get_id(this, "scroll");
    let can_move = animated
        && scroll != 0
        && !previous.is_empty()
        && previous != coming
        && runtime::send(scroll, "window", &[]) != 0;
    if can_move && style(this, 0) == CURL {
        return curling::turn(this, &coming, direction == FORWARD, completion, false);
    }
    forget_neighbors(this);
    for &page in &previous {
        if !coming.contains(&page) && !can_move {
            abandon(this, page);
        }
    }
    store(this, "viewControllers", &coming);
    for &page in &coming {
        adopt(this, page);
        runtime::send(page, "view", &[]);
    }
    if !can_move {
        arrange(this);
        refresh_dots_index(this);
        return call_block_later(completion, [1, 0, 0]);
    }
    // The old pages sit on the side the new ones leave behind, and scroll away.
    let forward = direction == FORWARD;
    let side = if forward { "before" } else { "after" };
    store(this, side, &previous);
    property_set(this, "asked", 1);
    property_set(this, "programmed", 1);
    property_set(this, "turning", 1);
    let kept = match completion {
        0 => 0,
        block => mach::block_copy(block as *mut _) as usize,
    };
    property_set(this, "completion", kept as u64);
    arrange(this);
    refresh_dots_index(this);
    let step = step(this);
    // `arrange` shows the new pages; go back to the old ones and move from there.
    let (from, to) = if forward { (0.0, step) } else { (step, 0.0) };
    send_point(scroll, "setContentOffset:", point_along(this, from));
    scroll_to(this, to);
}

fn finish_programmed(this: Id) {
    property_set(this, "programmed", 0);
    property_set(this, "turning", 0);
    for key in ["before", "after"] {
        for page in collections::array_items(get_id(this, key)) {
            if !shown(this).contains(&page) {
                abandon(this, page);
            }
        }
        property_set_object(this, key, 0);
    }
    property_set(this, "asked", 0);
    arrange(this);
    let kept = property_get(this, "completion").unwrap_or(0) as usize;
    if kept != 0 {
        property_set(this, "completion", 0);
        call_block_later(kept, [1, 0, 0]);
        mach::block_release(kept as *mut _);
    }
}
