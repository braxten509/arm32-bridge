//! `UIFindInteraction`: opening and closing the find bar over a view, and what the bar asks of the session.
//!
//! Used by `super::searching` (a text view's own) and programs. Uses `super::{navigator, sessions}`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, properties, presenting and dismissing, searching, and a text view as its
//! interaction's delegate.

use super::navigator;
use super::sessions::{BACKWARD, SHOWN_BY};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const DELEGATE: &str = "sessionDelegate";
const VIEW: &str = "view";
const SESSION: &str = "activeFindSession";
const NAVIGATOR: &str = "findNavigator";

pub(super) fn register() {
    let class = define_class("UIFindInteraction", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithSessionDelegate:", init as usize),
            ("sessionDelegate", session_delegate as usize),
            ("view", view as usize),
            ("willMoveToView:", will_move as usize),
            ("didMoveToView:", did_move as usize),
            ("activeFindSession", active_session as usize),
            ("isFindNavigatorVisible", is_visible as usize),
            ("findNavigatorVisible", is_visible as usize),
            ("searchText", search_text as usize),
            ("setSearchText:", set_search_text as usize),
            ("replacementText", replacement_text as usize),
            ("setReplacementText:", set_replacement_text as usize),
            ("optionsMenuProvider", menu_provider as usize),
            ("setOptionsMenuProvider:", set_menu_provider as usize),
            ("presentFindNavigatorShowingReplace:", present as usize),
            ("dismissFindNavigator", dismiss as usize),
            ("findNext", find_next as usize),
            ("findPrevious", find_previous as usize),
            ("updateResultCount", update_count as usize),
        ],
    );
    methods(
        runtime::class_named("UITextView"),
        &[("findInteraction:sessionForView:", text_view_session as usize)],
    );
}

fn object(this: Id, name: &'static str) -> Id {
    property_get(this, name).unwrap_or(0) as Id
}

extern "C" fn init(this: Id, _: Sel, delegate: Id) -> Id {
    property_set(this, DELEGATE, delegate as u64);
    this
}

extern "C" fn session_delegate(this: Id, _: Sel) -> Id {
    object(this, DELEGATE)
}

extern "C" fn view(this: Id, _: Sel) -> Id {
    object(this, VIEW)
}

extern "C" fn will_move(this: Id, selector: Sel, view: Id) {
    if view == 0 {
        dismiss(this, selector);
    }
}

extern "C" fn did_move(this: Id, _: Sel, view: Id) {
    property_set(this, VIEW, view as u64);
}

extern "C" fn active_session(this: Id, _: Sel) -> Id {
    object(this, SESSION)
}

extern "C" fn is_visible(this: Id, _: Sel) -> bool {
    object(this, NAVIGATOR) != 0
}

extern "C" fn search_text(this: Id, _: Sel) -> Id {
    object(this, "searchText")
}

extern "C" fn set_search_text(this: Id, _: Sel, text: Id) {
    keep_text(this, "searchText", text);
    let bar = object(this, NAVIGATOR);
    if bar != 0 {
        navigator::show_texts(bar);
        navigator::search(bar);
    }
}

extern "C" fn replacement_text(this: Id, _: Sel) -> Id {
    object(this, "replacementText")
}

extern "C" fn set_replacement_text(this: Id, _: Sel, text: Id) {
    keep_text(this, "replacementText", text);
    let bar = object(this, NAVIGATOR);
    if bar != 0 {
        navigator::show_texts(bar);
    }
}

fn keep_text(this: Id, name: &'static str, text: Id) {
    let copy = match text {
        0 => 0,
        text => runtime::send(text, "copy", &[]),
    };
    property_set_object(this, name, copy);
    counted::release(copy);
}

extern "C" fn menu_provider(this: Id, _: Sel) -> Id {
    object(this, "optionsMenuProvider")
}

extern "C" fn set_menu_provider(this: Id, _: Sel, block: usize) {
    let copy = match block {
        0 => 0,
        block => crate::apple_system::mach::block_copy(block as *mut _) as Id,
    };
    property_set_object(this, "optionsMenuProvider", copy);
    if copy != 0 {
        crate::apple_system::mach::block_release(copy as *mut _);
    }
}

// ----- Presenting and dismissing -----

fn told(this: Id, name: &str, session: Id) {
    let delegate = object(this, DELEGATE);
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, &[this, session]);
    }
}

extern "C" fn present(this: Id, _: Sel, with_replace: bool) {
    let view = object(this, VIEW);
    if view == 0 || runtime::send(view, "window", &[]) == 0 {
        return;
    }
    let bar = object(this, NAVIGATOR);
    if bar != 0 {
        navigator::show_replace(bar, with_replace);
        return;
    }
    let delegate = object(this, DELEGATE);
    let name = "findInteraction:sessionForView:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    let session = runtime::send(delegate, name, &[this, view]);
    if session == 0 {
        return;
    }
    property_set_object(this, SESSION, session);
    property_set(session, SHOWN_BY, this as u64);
    // What is selected is what is searched for first.
    let selected = runtime::responds(view, "selectedTextRange")
        .then(|| runtime::send(view, "selectedTextRange", &[]))
        .filter(|&range| range != 0)
        .map_or(0, |range| runtime::send(view, "textInRange:", &[range]));
    let has_line = selected != 0 && {
        let text = string::get(selected);
        !text.is_empty() && !text.contains('\n')
    };
    if has_line {
        keep_text(this, "searchText", selected);
    }
    let bar = navigator::open(this, view, with_replace);
    property_set_object(this, NAVIGATOR, bar);
    counted::release(bar);
    told(this, "findInteraction:didBeginFindSession:", session);
    navigator::show_texts(bar);
    navigator::search(bar);
}

extern "C" fn dismiss(this: Id, _: Sel) {
    let bar = object(this, NAVIGATOR);
    if bar == 0 {
        return;
    }
    counted::retain(bar);
    property_set_object(this, NAVIGATOR, 0);
    navigator::close(bar);
    counted::release(bar);
    let session = object(this, SESSION);
    if session != 0 {
        runtime::send(session, "invalidateFoundResults", &[]);
        if runtime::responds(session, "searchableObject") {
            let searched = runtime::send(session, "searchableObject", &[]);
            if searched != 0 {
                runtime::send(searched, "clearAllDecoratedFoundText", &[]);
            }
        }
        told(this, "findInteraction:didEndFindSession:", session);
        property_set(session, SHOWN_BY, 0);
        property_set_object(this, SESSION, 0);
    }
}

// ----- Searching -----

extern "C" fn find_next(this: Id, _: Sel) {
    let session = object(this, SESSION);
    if session != 0 {
        runtime::send(session, "highlightNextResultInDirection:", &[0]);
    }
}

extern "C" fn find_previous(this: Id, _: Sel) {
    let session = object(this, SESSION);
    if session != 0 {
        runtime::send(session, "highlightNextResultInDirection:", &[BACKWARD]);
    }
}

extern "C" fn update_count(this: Id, _: Sel) {
    let bar = object(this, NAVIGATOR);
    if bar != 0 {
        navigator::show_count(bar);
    }
}

// ----- A text view's own -----

extern "C" fn text_view_session(this: Id, _: Sel, _interaction: Id, _view: Id) -> Id {
    let made = runtime::send(runtime::class_named("UITextSearchingFindSession"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithSearchableObject:", &[this]))
}
