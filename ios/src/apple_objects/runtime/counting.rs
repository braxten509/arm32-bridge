//! Updates lock-free ARC dispatch when classes or their methods change.
//!
//! Classes borrow reference-counting behavior from their parent. Refresh
//! descendants in order so each one inherits the updated answer.

use crate::apple::shared::{game_objects, self_counted};

use super::{Class, Imp, Runtime, Sel};

const COUNTING_SELECTOR_NAMES: [&str; 7] = [
    "retain",
    "release",
    "retainWeakReference",
    "autorelease",
    "_tryRetain",
    "allowsWeakReference",
    "_isDeallocating",
];

impl Runtime {
    /// Installs an implementation supplied by a game or a loaded category.
    pub fn add_game_method(&mut self, class: Class, selector: Sel, implementation: Imp) {
        self.add_method(class, selector, implementation);
        if COUNTING_SELECTOR_NAMES
            .iter()
            .any(|name| self.selector(name) == Some(selector))
        {
            self.counting_overrides.insert((class, selector));
            self.refresh_counting(class);
        }
    }

    /// Tells `counted` how a class counts references, once it and its parent are recorded.
    pub(super) fn note_counting(&mut self, class: Class) {
        let [retain, release, retain_weakly, autorelease, try_retain, allows_weak, is_deallocating] =
            COUNTING_SELECTOR_NAMES.map(|name| self.sel(name));
        self_counted::note_selectors(retain, release, retain_weakly, autorelease);
        self_counted::note_weak_selectors(try_retain, allows_weak, is_deallocating);
        let Some(record) = self.classes.get(&class) else {
            return;
        };
        let own = |selector: Sel| {
            record.methods.get(&selector).map(|&implementation| {
                if record.from_game || self.counting_overrides.contains(&(class, selector)) {
                    implementation
                } else {
                    0
                }
            })
        };
        let methods = self_counted::OwnMethods {
            retain: own(retain),
            release: own(release),
            retain_weakly: own(retain_weakly),
            try_retain: own(try_retain),
            allows_weak: own(allows_weak),
            is_deallocating: own(is_deallocating),
            autorelease: own(autorelease),
        };
        self_counted::note_class(class, record.superclass, methods);
        game_objects::note_class(class, record.superclass, record.from_game, record.meta);
    }

    /// How many classes are above this one.
    fn depth_of(&self, class: Class) -> usize {
        std::iter::successors(Some(class), |at| {
            self.classes
                .get(at)
                .map(|record| record.superclass)
                .filter(|&parent| parent != 0)
        })
        .count()
    }

    /// Updates inherited reference counting in superclass order.
    pub(super) fn refresh_counting(&mut self, class: Class) {
        let mut below: Vec<(usize, Class)> = self
            .classes
            .keys()
            .filter(|&&other| self.is_subclass(other, class))
            .map(|&other| (self.depth_of(other), other))
            .collect();
        below.sort_unstable();
        for (_, other) in below {
            self.note_counting(other);
        }
    }
}
