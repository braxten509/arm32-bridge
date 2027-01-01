//! The direction of the screen in games from before iOS 6 that turn their pages themselves.
//!
//! Up to iOS 5 the system asked the first view controller whose view a game put into the window which ways it
//! may face, and turned the status bar with it. Games that turned everything else on their own put a hidden
//! page there only to be asked, and then went by `statusBarOrientation`. Nothing is turned here: the game does
//! that itself, and only wants to hear the direction.
//!
//! Used by `application` for `statusBarOrientation`, by `controls::bar_layout` and by `scene_windows::turning`. Uses
//! `super::{screen, state, window}`, `core_data::system_version` and `apple_objects::runtime`.
//!
//! Main parts, in order: `direction`, `faces_sideways`, `old_page_accepts` and the page that is asked.

use std::cell::Cell;

use super::screen::current_interface;
use super::state::view_state;
use super::window::{owner_of, stands_alone, windows};
use crate::apple::core_data::system_version::sdk_of_app;
use crate::apple_objects::runtime::{self, Id};

/// From this SDK on, the window's root view controller and its `supportedInterfaceOrientations` decide.
pub(super) const FIRST_SDK_WITH_MASKS: u32 = 6;
/// The order in which a direction is chosen when the present one will not do.
const PREFERRED: [isize; 4] = [3, 4, 1, 2];

thread_local! {
    /// Set while the page is asked: it may want to know the direction itself.
    static IS_ASKING: Cell<bool> = const { Cell::new(false) };
}

/// The direction the game's page wants to face, as a `UIInterfaceOrientation`; the screen's own if none is asked.
pub(super) fn direction() -> isize {
    let now = current_interface().orientation;
    if sdk_of_app().is_none_or(|sdk| sdk >= FIRST_SDK_WITH_MASKS) || IS_ASKING.with(Cell::get) {
        return now;
    }
    let page = asked_page();
    if page == 0 {
        return now;
    }
    IS_ASKING.with(|cell| cell.set(true));
    let accepts = |way: isize| {
        let answer = runtime::send(page, "shouldAutorotateToInterfaceOrientation:", &[way as usize]);
        answer & 0xff != 0
    };
    let chosen = [now].into_iter().chain(PREFERRED).find(|&way| accepts(way));
    IS_ASKING.with(|cell| cell.set(false));
    chosen.unwrap_or(now)
}

/// Whether a phone lies on its side, as the game sees it.
pub(in crate::apple::screens) fn faces_sideways() -> bool {
    matches!(direction(), 3 | 4)
}

/// Whether a game from before iOS 6 agrees to face `way`: its `page` (0: the one `direction` asks) is asked
/// way by way, and some turn their own pictures as they answer. Newer games answer by mask, and agree here.
pub(in crate::apple::screens) fn old_page_accepts(page: Id, way: isize) -> bool {
    if sdk_of_app().is_none_or(|sdk| sdk >= FIRST_SDK_WITH_MASKS) {
        return true;
    }
    let page = if page == 0 { asked_page() } else { page };
    if page == 0 {
        return true;
    }
    IS_ASKING.with(|cell| cell.set(true));
    let answer = runtime::send(page, "shouldAutorotateToInterfaceOrientation:", &[way as usize]);
    IS_ASKING.with(|cell| cell.set(false));
    answer & 0xff != 0
}

/// The first view controller whose view lies right in a window that has no root view controller.
fn asked_page() -> Id {
    windows()
        .into_iter()
        .filter(|&window| runtime::send(window, "rootViewController", &[]) == 0)
        .flat_map(|window| view_state(window).subviews.clone())
        .map(owner_of)
        .find(|&controller| controller != 0 && stands_alone(controller))
        .unwrap_or(0)
}
