//! What a navigation bar shows under its row of buttons, and how that shrinks as the content scrolls.
//!
//! Used by `controls::{bar_layout, navigation, scroll}` and `controls::bar_appearances`. Uses
//! `super`, `controls::{bar_appearances, bar_layout, fonts, helpers}`, `controls::scroll` and
//! `apple_objects::runtime`.
//!
//! Large titles and a stacked search bar make the bar taller. The controller's scroll view is inset by the
//! whole height; scrolling takes the search bar away first and then the large title. A bar that asks to be
//! minimized slides out of the way while scrolling.
//!
//! Main parts, in order: `register`, sizes, the content being watched, scrolling, and drawing.

use super::super::bar_appearances::{self, Part};
use super::super::bar_layout::navigation_height;
use super::super::fonts::{font, SYSTEM_FONT};
use super::super::helpers::{
    class_is, frame_of, get_flag, get_float, get_id, new_view_named, set_float, set_frame, Insets,
};
use super::super::scroll::content_offset_of;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const LARGE_ROW: f64 = 52.0;
const SUBTITLE_ROW: f64 = 20.0;
const SEARCH_ROW: f64 = 52.0;
const LARGE_SIZE: f64 = 34.0;
const SUBTITLE_SIZE: f64 = 15.0;
/// The large title is in bold, not in the semibold of the bar's other titles.
const LARGE_FONT: &str = ".HelveticaNeueInterface-Bold";
const SIDE: f64 = 16.0;
/// A phone on its side is lower than this, and has no large titles.
const COMPACT_HEIGHT: f64 = 500.0;
/// `UINavigationItemLargeTitleDisplayMode` values that say yes and no.
const ALWAYS: u64 = 1;
const NEVER: u64 = 2;
const INLINE: u64 = 3;
/// `UIScrollViewContentInsetAdjustmentNever`.
const NO_ADJUSTMENT: usize = 2;
/// The minimizing behaviors that move a bar.
const ON_SCROLL_DOWN: u64 = 2;
const ON_SCROLL_UP: u64 = 3;

pub(super) fn register() {
    methods(
        runtime::class_named("UINavigationBar"),
        &[
            ("prefersLargeTitles", prefers as usize),
            ("setPrefersLargeTitles:", set_prefers as usize),
            ("largeTitleTextAttributes", large_attributes as usize),
            ("setLargeTitleTextAttributes:", set_large_attributes as usize),
        ],
    );
}

extern "C" fn prefers(this: Id, _: Sel) -> bool {
    get_flag(this, "prefersLargeTitles", false)
}

extern "C" fn set_prefers(this: Id, _: Sel, value: bool) {
    property_set(this, "prefersLargeTitles", value.into());
    super::changed();
}

extern "C" fn large_attributes(this: Id, _: Sel) -> Id {
    get_id(this, "largeTitleTextAttributes")
}

extern "C" fn set_large_attributes(this: Id, _: Sel, attributes: Id) {
    property_set_object(this, "largeTitleTextAttributes", attributes);
    super::changed();
}

// ----- Sizes -----

fn items_of(bar: Id) -> Vec<Id> {
    collections::array_items(get_id(bar, "items"))
}

/// Whether the item on top is one to show with a large title.
pub(in crate::apple::screens::controls) fn shows_large(bar: Id) -> bool {
    let (width, height, _) = screen_points();
    let compact = width > height && height < COMPACT_HEIGHT;
    if compact || !class_is(bar, "UINavigationBar") || !get_flag(bar, "prefersLargeTitles", false) {
        return false;
    }
    // An item that leaves it open does as the one before it.
    let mut large = true;
    let items = items_of(bar);
    for &item in &items {
        match property_get(item, "largeTitleDisplayMode").unwrap_or(0) {
            ALWAYS => large = true,
            NEVER | INLINE => large = false,
            _ => {}
        }
    }
    !items.is_empty() && large
}

/// The search bar of an item that stands under the row of buttons, or 0.
fn stacked_search(item: Id) -> Id {
    if item == 0 {
        return 0;
    }
    let controller = get_id(item, "searchController");
    let placement = property_get(item, "preferredSearchBarPlacement").unwrap_or(0);
    match controller != 0 && (placement == 0 || placement == 2) {
        true => runtime::send(controller, "searchBar", &[]),
        false => 0,
    }
}

/// The item that opens the search of an item whose search is one of the bar's buttons, or 0.
pub(in crate::apple::screens::controls) fn search_button(item: Id) -> Id {
    let placement = property_get(item, "preferredSearchBarPlacement").unwrap_or(0);
    match get_id(item, "searchController") != 0 && matches!(placement, 1 | 3 | 4) {
        true => runtime::send(item, "searchBarPlacementBarButtonItem", &[]),
        false => 0,
    }
}

struct Sizes {
    large: f64,
    search: f64,
    search_hides: bool,
}

impl Sizes {
    fn of(bar: Id) -> Sizes {
        let item = items_of(bar).last().copied().unwrap_or(0);
        let mut large = 0.0;
        // A search under way has taken the large title's place.
        let searching = item != 0 && super::super::search::takes_title_room(get_id(item, "searchController"));
        if shows_large(bar) && !searching {
            let has_line = [
                "subtitle",
                "largeSubtitle",
                "largeAttributedSubtitle",
                "largeSubtitleView",
            ]
            .iter()
            .any(|&key| get_id(item, key) != 0);
            large = LARGE_ROW + if has_line { SUBTITLE_ROW } else { 0.0 };
        }
        Sizes {
            large,
            search: if stacked_search(item) != 0 { SEARCH_ROW } else { 0.0 },
            search_hides: item != 0 && get_flag(item, "hidesSearchBarWhenScrolling", true),
        }
    }

    fn whole(&self) -> f64 {
        self.large + self.search
    }

    /// How far scrolling can shrink the bar.
    fn collapsible(&self) -> f64 {
        self.large + if self.search_hides { self.search } else { 0.0 }
    }

    /// The heights of the large title and the search bar after `collapsed` points have gone.
    fn visible(&self, collapsed: f64) -> (f64, f64) {
        let from_search = if self.search_hides {
            collapsed.clamp(0.0, self.search)
        } else {
            0.0
        };
        let from_large = (collapsed - from_search).clamp(0.0, self.large);
        (self.large - from_large, self.search - from_search)
    }
}

fn collapsed(bar: Id, sizes: &Sizes) -> f64 {
    get_float(bar, "barCollapsed", 0.0).clamp(0.0, sizes.collapsible())
}

/// How much taller than its row of buttons the bar is now.
pub(in crate::apple::screens::controls) fn extra(bar: Id) -> f64 {
    let sizes = Sizes::of(bar);
    if get_id(bar, "owningNavigationController") == 0 {
        // A bar the app placed itself shows what the app left room for.
        return (frame_of(bar).size.height - navigation_height()).clamp(0.0, sizes.whole());
    }
    let (large, search) = sizes.visible(collapsed(bar, &sizes));
    large + search
}

/// How much taller than its row the bar is before anything has scrolled.
pub(in crate::apple::screens::controls) fn full_extra(bar: Id) -> f64 {
    Sizes::of(bar).whole()
}

/// Whether an active search hides the navigation bar's own row and leaves only the search bar.
pub(in crate::apple::screens::controls) fn hides_top_row(bar: Id) -> bool {
    let item = items_of(bar).last().copied().unwrap_or(0);
    item != 0 && stacked_search(item) != 0 && super::super::search::takes_title_room(get_id(item, "searchController"))
}

/// The row height above the large title or search bar: zero while active search hides the bar.
fn top_row(bar: Id) -> f64 {
    if hides_top_row(bar) {
        0.0
    } else {
        navigation_height()
    }
}

/// Where a navigation controller's bar stands.
pub(in crate::apple::screens::controls) fn bar_frame(bar: Id, width: f64) -> Rect {
    let height = top_row(bar) + extra(bar);
    let top = if get_flag(bar, "barMinimized", false) {
        -height
    } else {
        0.0
    };
    Rect::new(0.0, top, width, height)
}

/// Gives a controller's bar the height its item asks for and has the content laid out again.
pub(super) fn fit(bar: Id) {
    let controller = get_id(bar, "owningNavigationController");
    if controller == 0 {
        return;
    }
    let width = frame_of(bar).size.width;
    set_frame(bar, bar_frame(bar, width));
    let view = get_id(controller, "view");
    if view != 0 {
        runtime::send(view, "setNeedsLayout", &[]);
    }
}

// ----- The content being watched -----

/// The scroll view a controller's content scrolls in, or 0.
pub(in crate::apple::screens::controls) fn content_scroll(hosted: Id) -> Id {
    if hosted == 0 || class_is(hosted, "UIScrollView") {
        return hosted;
    }
    let first = view_state(hosted).subviews.first().copied().unwrap_or(0);
    let fills = first != 0 && class_is(first, "UIScrollView") && frame_of(first).origin.y <= 0.5;
    if fills {
        first
    } else {
        0
    }
}

fn own_inset(scroll: Id) -> f64 {
    match property_get(scroll, "contentInset") {
        // SAFETY: the pointer the inset's setter kept.
        Some(pointer) if pointer != 0 => unsafe { (*(pointer as *const Insets)).top },
        _ => 0.0,
    }
}

fn set_bar_inset(scroll: Id, inset: f64) {
    let before = get_float(scroll, "barInsetTop", 0.0);
    if inset != before {
        set_float(scroll, "barInsetTop", inset);
        let offset = content_offset_of(scroll);
        // Content that stood at its old top stays at the top.
        if offset.y <= 0.5 - (before + own_inset(scroll)) {
            let top = Point {
                x: offset.x,
                y: -(inset + own_inset(scroll)),
            };
            send_struct(scroll, "setContentOffset:", top);
        }
    }
}

/// Insets `hosted`'s scroll view under the bar and follows its scrolling; 0 stops following.
pub(in crate::apple::screens::controls) fn watch(bar: Id, hosted: Id) {
    let scroll = content_scroll(hosted);
    let previous = get_id(bar, "watchedScroll");
    if previous != 0 && previous != scroll && get_id(previous, "barWatcher") == bar {
        property_set(previous, "barWatcher", 0);
        set_bar_inset(previous, 0.0);
    }
    property_set(bar, "watchedScroll", scroll as u64);
    let item = items_of(bar).last().copied().unwrap_or(0);
    if get_id(bar, "watchedItem") != item || scroll == 0 {
        property_set(bar, "watchedItem", item as u64);
        set_float(bar, "barCollapsed", 0.0);
        set_float(bar, "barLastScroll", 0.0);
        property_set(bar, "barScrolled", 0);
        property_set(bar, "barMinimized", 0);
    }
    if scroll == 0 {
        return;
    }
    let behavior = runtime::send(scroll, "contentInsetAdjustmentBehavior", &[]);
    let inset = match behavior == NO_ADJUSTMENT {
        true => 0.0,
        false => top_row(bar) + full_extra(bar),
    };
    property_set(scroll, "barWatcher", bar as u64);
    set_bar_inset(scroll, inset);
    scrolled(bar, scroll);
}

// ----- Scrolling -----

/// What the content under the navigation controller's toolbar means for that bar's look.
fn tell_toolbar(bar: Id, scroll: Id) {
    let controller = get_id(bar, "owningNavigationController");
    let toolbar = if controller == 0 {
        0
    } else {
        get_id(controller, "toolbar")
    };
    if toolbar == 0 {
        return;
    }
    let end = content_offset_of(scroll).y + frame_of(scroll).size.height;
    let under = get_float(scroll, "contentSize.h", 0.0) - end > 0.5;
    if under != get_flag(toolbar, "barScrolled", false) {
        property_set(toolbar, "barScrolled", under.into());
        super::super::bars::refresh_bar(toolbar);
    }
}

/// Follows the watched scroll view: shrinks the bar, changes its look and minimizes it.
pub(in crate::apple::screens::controls) fn scrolled(bar: Id, scroll: Id) {
    if get_id(bar, "watchedScroll") != scroll {
        return;
    }
    tell_toolbar(bar, scroll);
    let top = get_float(scroll, "barInsetTop", 0.0) + own_inset(scroll);
    let gone = content_offset_of(scroll).y + top;
    let last = get_float(bar, "barLastScroll", 0.0);
    set_float(bar, "barLastScroll", gone);
    let sizes = Sizes::of(bar);
    let shrunk = gone.clamp(0.0, sizes.collapsible());
    let behind = gone > 0.5;
    let item = items_of(bar).last().copied().unwrap_or(0);
    let behavior = property_get(item, "navigationBarMinimizeBehavior").unwrap_or(0);
    let was_minimized = get_flag(bar, "barMinimized", false);
    let far = gone > sizes.collapsible() + navigation_height();
    let (down, up) = (gone > last + 1.0, gone < last - 1.0);
    let minimized = match behavior {
        ON_SCROLL_DOWN if down && far => true,
        ON_SCROLL_DOWN if up || !behind => false,
        ON_SCROLL_UP if up && far => true,
        ON_SCROLL_UP if down || !behind => false,
        ON_SCROLL_DOWN | ON_SCROLL_UP => was_minimized,
        _ => false,
    };
    let unchanged = shrunk == get_float(bar, "barCollapsed", 0.0)
        && behind == get_flag(bar, "barScrolled", false)
        && minimized == was_minimized;
    if unchanged {
        return;
    }
    set_float(bar, "barCollapsed", shrunk);
    property_set(bar, "barScrolled", behind.into());
    property_set(bar, "barMinimized", minimized.into());
    if get_id(bar, "owningNavigationController") != 0 {
        set_frame(bar, bar_frame(bar, frame_of(bar).size.width));
    }
    super::super::bars::refresh_bar(bar);
}

// ----- Drawing -----

/// Whether the large title stands in for the one in the row of buttons.
pub(super) fn small_title_hidden(bar: Id) -> bool {
    let sizes = Sizes::of(bar);
    sizes.large > 0.0 && extra(bar) > 0.0 && sizes.visible(collapsed(bar, &sizes)).0 > SIDE
}

fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    runtime::send(parent, "addSubview:", &[view]);
    counted::release(view);
    view
}

fn line(parent: Id, frame: Rect, plain: Id, attributed: Id, letters: Id, color: Id) {
    let label = part(parent, "UILabel", frame);
    runtime::send(label, "setFont:", &[letters]);
    runtime::send(label, "setTextColor:", &[color]);
    match attributed {
        0 => runtime::send(label, "setText:", &[plain]),
        rich => runtime::send(label, "setAttributedText:", &[rich]),
    };
}

/// The large title and its line, clipped to what scrolling has left of their row.
fn draw_large(bar: Id, item: Id, row: f64, visible: f64, whole: f64) {
    let width = frame_of(bar).size.width;
    let clip = part(bar, "UIView", Rect::new(0.0, row, width, visible));
    property_set(clip, "barManaged", 1);
    runtime::send(clip, "setClipsToBounds:", &[1]);
    let inner = (width - 2.0 * SIDE).max(0.0);
    // The words move up under the row of buttons.
    let top = visible - whole + 2.0;
    let usual = font(LARGE_FONT, LARGE_SIZE);
    let (letters, (color, _)) = bar_appearances::title_look(bar, Part::LargeTitle, usual);
    let title = match get_id(item, "largeTitle") {
        0 => get_id(item, "title"),
        own => own,
    };
    let rich = match get_id(item, "largeTitle") {
        0 => get_id(item, "attributedTitle"),
        _ => 0,
    };
    line(clip, Rect::new(SIDE, top, inner, 44.0), title, rich, letters, color);
    if whole <= LARGE_ROW {
        return;
    }
    let under = Rect::new(SIDE, top + 44.0, inner, SUBTITLE_ROW);
    let view = get_id(item, "largeSubtitleView");
    if view != 0 {
        set_frame(view, under);
        runtime::send(clip, "addSubview:", &[view]);
        return;
    }
    let usual = font(SYSTEM_FONT, SUBTITLE_SIZE);
    let (letters, (color, chosen)) = bar_appearances::title_look(bar, Part::LargeSubtitle, usual);
    let color = match chosen {
        true => color,
        false => runtime::send(runtime::class_named("UIColor"), "secondaryLabelColor", &[]),
    };
    let plain = match get_id(item, "largeSubtitle") {
        0 => get_id(item, "subtitle"),
        own => own,
    };
    line(
        clip,
        under,
        plain,
        get_id(item, "largeAttributedSubtitle"),
        letters,
        color,
    );
}

/// Draws what stands under the row of buttons; `row` is that row's height.
pub(in crate::apple::screens::controls) fn lay_below(bar: Id, item: Id, row: f64) {
    let sizes = Sizes::of(bar);
    let room = extra(bar);
    let (large, search) = match get_id(bar, "owningNavigationController") {
        0 => sizes.visible((sizes.whole() - room).max(0.0)),
        _ => sizes.visible(collapsed(bar, &sizes)),
    };
    if large > 0.0 && room > 0.0 {
        draw_large(bar, item, row, large, sizes.large);
    }
    // The search bar is not made anew with each drawing: it may hold the keyboard.
    let field = if search > 0.0 && room > 0.0 {
        stacked_search(item)
    } else {
        0
    };
    let shown = get_id(bar, "shownSearch");
    if shown != 0 && shown != field && view_state(shown).superview == bar {
        runtime::send(shown, "removeFromSuperview", &[]);
        super::super::search::bar_moved(get_id(shown, "searchController"));
    }
    property_set(bar, "shownSearch", field as u64);
    if field != 0 {
        let width = frame_of(bar).size.width;
        set_frame(field, Rect::new(0.0, row + large, width, search));
        runtime::send(field, "setClipsToBounds:", &[1]);
        if view_state(field).superview != bar {
            runtime::send(bar, "addSubview:", &[field]);
        }
        super::super::search::bar_moved(get_id(item, "searchController"));
    }
}
