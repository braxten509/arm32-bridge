//! `UISearchController` and `UISearchContainerViewController`: a search over the screen below the bar.
//!
//! Used by `super` and `super::bar`. Uses `super::{bar, suggestions}`, `controls::{bar_items, helpers}`,
//! `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Editing the bar makes the search active: the screen below is dimmed until something is typed, then the
//! results controller's view lies over it. Suggestions are listed on top.
//!
//! Main parts, in order: `register`, settings, becoming active, the overlay, and the container.

use super::{bar, suggestions};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::bar_items;
use crate::apple::screens::controls::helpers::{
    class_is, colored, frame_of, get_flag, get_id, new_view_named, set_frame, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::views::{load_default_view, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const TOUCH_UP_INSIDE: usize = 1 << 6;
const DIM: [f64; 4] = [0.0, 0.0, 0.0, 0.2];

/// Generates the getter and setter of a yes-or-no, `$then` done after setting.
macro_rules! flag {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            get_flag(this, $key, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: bool) {
            property_set(this, $key, value.into());
            lay_over(this);
        }
    };
}

flag!(obscures, set_obscures, "obscuresBackgroundDuringPresentation", true);
flag!(hides, set_hides, "hidesNavigationBarDuringPresentation", true);
flag!(auto_cancel, set_auto_cancel, "automaticallyShowsCancelButton", true);
flag!(auto_scope, set_auto_scope, "automaticallyShowsScopeBar", true);
flag!(
    ignores,
    set_ignores,
    "ignoresSearchSuggestionsForSearchResultsController",
    false
);

extern "C" fn auto_results(this: Id, _: Sel) -> bool {
    get_flag(this, "automaticallyShowsSearchResultsController", true)
}

extern "C" fn set_auto_results(this: Id, _: Sel, value: bool) {
    property_set(this, "automaticallyShowsSearchResultsController", value.into());
    if value {
        property_set(this, "explicitShowsResults", 0);
    }
    lay_over(this);
}

pub(super) fn register() {
    let controller = define_class("UISearchController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("init", init as usize),
            ("initWithSearchResultsController:", init_with as usize),
            ("searchBar", search_bar as usize),
            ("searchResultsController", results as usize),
            ("searchResultsUpdater", updater as usize),
            ("setSearchResultsUpdater:", set_updater as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("isActive", active as usize),
            ("setActive:", set_active as usize),
            ("obscuresBackgroundDuringPresentation", obscures as usize),
            ("setObscuresBackgroundDuringPresentation:", set_obscures as usize),
            ("dimsBackgroundDuringPresentation", obscures as usize),
            ("setDimsBackgroundDuringPresentation:", set_obscures as usize),
            ("hidesNavigationBarDuringPresentation", hides as usize),
            ("setHidesNavigationBarDuringPresentation:", set_hides as usize),
            ("automaticallyShowsCancelButton", auto_cancel as usize),
            ("setAutomaticallyShowsCancelButton:", set_auto_cancel as usize),
            ("automaticallyShowsSearchResultsController", auto_results as usize),
            (
                "setAutomaticallyShowsSearchResultsController:",
                set_auto_results as usize,
            ),
            ("showsSearchResultsController", shows_results as usize),
            ("setShowsSearchResultsController:", set_shows_results as usize),
            ("automaticallyShowsScopeBar", auto_scope as usize),
            ("setAutomaticallyShowsScopeBar:", set_auto_scope as usize),
            ("scopeBarActivation", scope_activation as usize),
            ("setScopeBarActivation:", set_scope_activation as usize),
            ("searchSuggestions", search_suggestions as usize),
            ("setSearchSuggestions:", set_search_suggestions as usize),
            ("ignoresSearchSuggestionsForSearchResultsController", ignores as usize),
            (
                "setIgnoresSearchSuggestionsForSearchResultsController:",
                set_ignores as usize,
            ),
            ("loadView", load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("viewDidAppear:", appeared as usize),
            ("gamebridgeSuggestionPicked:", picked as usize),
            ("gamebridgeDimTapped:", dim_tapped as usize),
        ],
    );
    let container = define_class(
        "UISearchContainerViewController",
        "UIViewController",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        container,
        &[
            ("initWithSearchController:", init_container as usize),
            ("searchController", contained as usize),
            ("viewWillLayoutSubviews", layout_container as usize),
        ],
    );
}

// ----- Settings -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn init_with(this: Id, _: Sel, results: Id) -> Id {
    property_set_object(this, "searchResultsController", results);
    this
}

/// The controller's search bar, made when first asked for.
fn bar_of(this: Id) -> Id {
    let known = get_id(this, "searchBar");
    if known != 0 {
        return known;
    }
    let made = new_view_named("UISearchBar", Rect::new(0.0, 0.0, 320.0, 56.0));
    property_set(made, "searchController", this as u64);
    // A bar made alone has no words of its own.
    runtime::send(made, "setPlaceholder:", &[string::hand_out("Search")]);
    property_set_object(this, "searchBar", made);
    counted::release(made);
    made
}

extern "C" fn search_bar(this: Id, _: Sel) -> Id {
    bar_of(this)
}

extern "C" fn results(this: Id, _: Sel) -> Id {
    get_id(this, "searchResultsController")
}

extern "C" fn updater(this: Id, _: Sel) -> Id {
    get_id(this, "searchResultsUpdater")
}

extern "C" fn set_updater(this: Id, _: Sel, value: Id) {
    property_set(this, "searchResultsUpdater", value as u64);
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn scope_activation(this: Id, _: Sel) -> isize {
    property_get(this, "scopeBarActivation").unwrap_or(0) as isize
}

extern "C" fn set_scope_activation(this: Id, _: Sel, value: isize) {
    property_set(this, "scopeBarActivation", value as u64);
}

extern "C" fn shows_results(this: Id, _: Sel) -> bool {
    if get_flag(this, "automaticallyShowsSearchResultsController", true)
        && !get_flag(this, "explicitShowsResults", false)
    {
        get_flag(this, "active", false) && !text_of_bar(this).is_empty()
    } else {
        get_flag(this, "showsSearchResultsController", false)
    }
}

extern "C" fn set_shows_results(this: Id, _: Sel, value: bool) {
    property_set(this, "showsSearchResultsController", value.into());
    property_set(this, "explicitShowsResults", 1);
    property_set(this, "automaticallyShowsSearchResultsController", 0);
    lay_over(this);
}

extern "C" fn search_suggestions(this: Id, _: Sel) -> Id {
    get_id(this, "searchSuggestions")
}

extern "C" fn set_search_suggestions(this: Id, _: Sel, value: Id) {
    property_set_object(this, "searchSuggestions", value);
    lay_over(this);
}

fn text_of_bar(this: Id) -> String {
    let text = runtime::send(bar::field_of(bar_of(this)), "text", &[]);
    if text == 0 {
        String::new()
    } else {
        string::get(text)
    }
}

// ----- Becoming active -----

fn tell(listener: Id, message: &str, arguments: &[usize]) {
    if listener != 0 && runtime::responds(listener, message) {
        runtime::send(listener, message, arguments);
    }
}

fn update(this: Id) {
    let listener = get_id(this, "searchResultsUpdater");
    tell(listener, "updateSearchResultsForSearchController:", &[this]);
}

extern "C" fn active(this: Id, _: Sel) -> bool {
    get_flag(this, "active", false)
}

extern "C" fn set_active(this: Id, _: Sel, value: bool) {
    if get_flag(this, "active", false) == value {
        return;
    }
    let listener = get_id(this, "delegate");
    let search = bar_of(this);
    if value {
        tell(listener, "willPresentSearchController:", &[this]);
        tell(listener, "presentSearchController:", &[this]);
    } else {
        tell(listener, "willDismissSearchController:", &[this]);
    }
    property_set(this, "active", value.into());
    if get_flag(this, "automaticallyShowsCancelButton", true) {
        runtime::send(search, "setShowsCancelButton:", &[usize::from(value)]);
    }
    let titles = runtime::send(search, "scopeButtonTitles", &[]);
    if get_flag(this, "automaticallyShowsScopeBar", true) && titles != 0 {
        runtime::send(search, "setShowsScopeBar:", &[usize::from(value)]);
    }
    if !value {
        let field = bar::field_of(search);
        runtime::send(field, "setText:", &[string::hand_out("")]);
        runtime::send(field, "resignFirstResponder", &[]);
        if runtime::send(this, "presentingViewController", &[]) != 0 {
            runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
        }
    }
    // The bar holding the search gives the title's place up or takes it back.
    bar_items::changed();
    lay_over(this);
    update(this);
    let done = match value {
        true => "didPresentSearchController:",
        false => "didDismissSearchController:",
    };
    tell(listener, done, &[this]);
}

/// The bar's field began to be edited.
pub(super) fn began(this: Id) {
    set_active(this, 0, true);
}

pub(super) fn cancelled(this: Id) {
    set_active(this, 0, false);
}

/// The text or the scope is another.
pub(super) fn changed(this: Id) {
    if get_flag(this, "active", false) {
        lay_over(this);
        update(this);
    }
}

pub(super) fn hides_navigation(this: Id) -> bool {
    get_flag(this, "active", false) && get_flag(this, "hidesNavigationBarDuringPresentation", true)
}

/// Updates the search overlay frame after its search bar has been moved.
pub(super) fn refresh_overlay(this: Id) {
    lay_over(this);
}

extern "C" fn picked(this: Id, _: Sel, suggestion: Id) {
    let listener = get_id(this, "searchResultsUpdater");
    let message = "updateSearchResultsForSearchController:selectingSearchSuggestion:";
    tell(listener, message, &[this, suggestion]);
}

extern "C" fn dim_tapped(this: Id, _: Sel, _sender: Id) {
    set_active(this, 0, false);
}

// ----- The overlay -----

/// The place in the window below the search bar, and the window.
fn room_below(this: Id) -> Option<(Id, Rect)> {
    let search = bar_of(this);
    let mut top = view_state(search).superview;
    if top == 0 {
        return None;
    }
    while view_state(top).superview != 0 && !class_is(top, "UIWindow") {
        top = view_state(top).superview;
    }
    let selector = runtime::sel("convertRect:toView:");
    let found = runtime::imp_for(search, selector)?;
    // SAFETY: `-convertRect:toView:` takes a rectangle and a view, and answers a rectangle.
    let convert: extern "C" fn(Id, Sel, Rect, Id) -> Rect = unsafe { std::mem::transmute(found) };
    let own = frame_of(search).size;
    let place = convert(search, selector, Rect::new(0.0, 0.0, own.width, own.height), top);
    let size = frame_of(top).size;
    let below = place.origin.y + place.size.height;
    Some((top, Rect::new(0.0, below, size.width, (size.height - below).max(0.0))))
}

fn take_away(this: Id) {
    let overlay = get_id(this, "overlay");
    if overlay == 0 {
        return;
    }
    hide_results(this);
    suggestions::show(this, 0, &[], Rect::default());
    runtime::send(overlay, "removeFromSuperview", &[]);
    property_set_object(this, "overlay", 0);
}

fn hide_results(this: Id) {
    let shown = get_id(this, "shownResults");
    if shown == 0 {
        return;
    }
    let view = runtime::send(shown, "view", &[]);
    runtime::send(shown, "viewWillDisappear:", &[0]);
    runtime::send(view, "removeFromSuperview", &[]);
    runtime::send(shown, "viewDidDisappear:", &[0]);
    property_set(this, "shownResults", 0);
}

fn show_results(this: Id, overlay: Id) {
    let results = get_id(this, "searchResultsController");
    if results == 0 {
        return;
    }
    if runtime::send(results, "parentViewController", &[]) != this {
        runtime::send(this, "addChildViewController:", &[results]);
        runtime::send(results, "didMoveToParentViewController:", &[this]);
    }
    let view = runtime::send(results, "view", &[]);
    let size = frame_of(overlay).size;
    set_frame(view, Rect::new(0.0, 0.0, size.width, size.height));
    if view_state(view).superview != overlay {
        property_set(this, "shownResults", results as u64);
        runtime::send(results, "viewWillAppear:", &[0]);
        runtime::send(overlay, "addSubview:", &[view]);
        runtime::send(results, "viewDidAppear:", &[0]);
    }
}

/// Brings what lies over the screen in step with the search.
fn lay_over(this: Id) {
    let room = if get_flag(this, "active", false) {
        room_below(this)
    } else {
        None
    };
    let Some((window, place)) = room else {
        take_away(this);
        return;
    };
    let mut overlay = get_id(this, "overlay");
    if overlay == 0 {
        overlay = new_view_named("UIControl", place);
        let action = [this, runtime::sel("gamebridgeDimTapped:"), TOUCH_UP_INSIDE];
        runtime::send(overlay, "addTarget:action:forControlEvents:", &action);
        property_set_object(this, "overlay", overlay);
        counted::release(overlay);
    }
    set_frame(overlay, place);
    if view_state(overlay).superview != window {
        runtime::send(window, "addSubview:", &[overlay]);
    }
    let results = shows_results(this, 0) && get_id(this, "searchResultsController") != 0;
    let offered = collections::array_items(get_id(this, "searchSuggestions"));
    let list = if results && get_flag(this, "ignoresSearchSuggestionsForSearchResultsController", false) {
        Vec::new()
    } else {
        offered
    };
    let dims = get_flag(this, "obscuresBackgroundDuringPresentation", true) && !results && list.is_empty();
    let color = if dims { colored(DIM) } else { colored([0.0; 4]) };
    runtime::send(overlay, "setBackgroundColor:", &[color]);
    // With nothing to show and nothing to dim, touches go to the screen below.
    let takes = dims || results || !list.is_empty();
    runtime::send(overlay, "setUserInteractionEnabled:", &[usize::from(takes)]);
    if results {
        show_results(this, overlay);
    } else {
        hide_results(this);
    }
    let whole = Rect::new(0.0, 0.0, place.size.width, place.size.height);
    suggestions::show(this, overlay, &list, whole);
}

// ----- Presented on its own, and the container -----

extern "C" fn load(this: Id, _: Sel) {
    load_default_view(this);
    let view = runtime::send(this, "view", &[]);
    let white = runtime::send(runtime::class_named("UIColor"), "systemBackgroundColor", &[]);
    runtime::send(view, "setBackgroundColor:", &[white]);
}

/// A search controller that is itself the screen carries its bar at the top.
extern "C" fn will_layout(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let search = bar_of(this);
    let holder = view_state(search).superview;
    if holder == 0 || holder == view {
        let width = frame_of(view).size.width;
        set_frame(search, Rect::new(0.0, 0.0, width, bar::height_of(search).max(56.0)));
        runtime::send(view, "addSubview:", &[search]);
        lay_over(this);
    }
}

extern "C" fn appeared(this: Id, _: Sel, _animated: u8) {
    set_active(this, 0, true);
    runtime::send(bar_of(this), "becomeFirstResponder", &[]);
}

extern "C" fn init_container(this: Id, _: Sel, search: Id) -> Id {
    property_set_object(this, "searchController", search);
    this
}

extern "C" fn contained(this: Id, _: Sel) -> Id {
    get_id(this, "searchController")
}

extern "C" fn layout_container(this: Id, _: Sel) {
    let search = get_id(this, "searchController");
    if search == 0 {
        return;
    }
    if runtime::send(search, "parentViewController", &[]) != this {
        runtime::send(this, "addChildViewController:", &[search]);
        runtime::send(search, "didMoveToParentViewController:", &[this]);
    }
    let view = runtime::send(this, "view", &[]);
    let inner = runtime::send(search, "view", &[]);
    let size = frame_of(view).size;
    set_frame(inner, Rect::new(0.0, 0.0, size.width, size.height));
    if view_state(inner).superview != view {
        runtime::send(view, "addSubview:", &[inner]);
    }
}
