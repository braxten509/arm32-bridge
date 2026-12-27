//! A screen that comes or goes for another one, together with the screens inside it.
//!
//! Used by `super::{presentation, modal_dismiss}`. Uses `super::window` and `shared::{counted, properties}`.
//!
//! Main part: `Passing`, made as the start is told and used up as the end is.

use super::window::{controllers_in, will_appear, will_disappear};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// The screens that were told that they come or go, in Apple's order, each with a reference held.
pub(super) struct Passing {
    screens: Vec<Id>,
    /// What each of them is marked with until it hears the end.
    mark: &'static str,
}

impl Passing {
    /// Nobody was told anything.
    pub(super) fn nobody() -> Passing {
        Passing {
            screens: Vec::new(),
            mark: "",
        }
    }

    /// Tells `controller` and those inside its `view` that they come.
    pub(super) fn arriving(controller: Id, view: Id, animated: bool) -> Passing {
        Passing::told(controller, view, "appearing", |screen| will_appear(screen, animated))
    }

    /// Tells `controller` and those inside its `view` that they go.
    pub(super) fn leaving(controller: Id, view: Id, animated: bool) -> Passing {
        Passing::told(controller, view, "disappearing", |screen| {
            will_disappear(screen, animated)
        })
    }

    fn told(controller: Id, view: Id, mark: &'static str, tell: impl Fn(Id) -> bool) -> Passing {
        let mut screens = if view == 0 { Vec::new() } else { controllers_in(view) };
        if !screens.contains(&controller) {
            screens.insert(0, controller);
        }
        screens.retain(|&screen| tell(screen));
        for &screen in &screens {
            counted::retain(screen);
        }
        Passing { screens, mark }
    }

    /// Tells the end with `tell`, except to those that were taken away or came back in between.
    pub(super) fn end(self, tell: impl Fn(Id)) {
        for screen in self.screens {
            if property_get(screen, self.mark) == Some(1) {
                tell(screen);
            }
            counted::release(screen);
        }
    }
}
