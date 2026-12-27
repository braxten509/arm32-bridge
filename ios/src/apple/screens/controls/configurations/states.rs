//! `UIViewConfigurationState` and `UICellConfigurationState`: whether a view is chosen, pressed, edited and so on.
//!
//! Used by `super::{register, background, content, hosting}`. Uses `shared::described`, `core_data::collections` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, making, comparing, a program's own states, and `Marks`.

use super::same_values;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const VIEW_STATE: &str = "UIViewConfigurationState";
pub(super) const CELL_STATE: &str = "UICellConfigurationState";
pub(super) const UNAVAILABLE_STATE: &str = "UIContentUnavailableConfigurationState";
const CUSTOM: &str = "customStates";

const CLASSES: &[Described] = &[
    Described {
        name: VIEW_STATE,
        properties: &[
            ("traitCollection", Strong),
            ("disabled", Flag(false)),
            ("highlighted", Flag(false)),
            ("selected", Flag(false)),
            ("focused", Flag(false)),
            ("pinned", Flag(false)),
            (CUSTOM, Copied),
        ],
        ..BARE
    },
    Described {
        name: CELL_STATE,
        parent: VIEW_STATE,
        properties: &[
            ("editing", Flag(false)),
            ("expanded", Flag(false)),
            ("swiped", Flag(false)),
            ("reordering", Flag(false)),
            ("cellDragState", Whole(0)),
            ("cellDropState", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: UNAVAILABLE_STATE,
        properties: &[("traitCollection", Strong), ("searchText", Copied), (CUSTOM, Copied)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for class in [VIEW_STATE, UNAVAILABLE_STATE] {
        methods(
            runtime::class_named(class),
            &[
                ("initWithTraitCollection:", init_with_traits as usize),
                ("isEqual:", is_equal as usize),
                ("hash", hash as usize),
                ("customStateForKey:", custom as usize),
                ("setCustomState:forKey:", set_custom as usize),
                ("objectForKeyedSubscript:", custom as usize),
                ("setObject:forKeyedSubscript:", set_custom as usize),
            ],
        );
    }
}

extern "C" fn init_with_traits(this: Id, _: Sel, traits: Id) -> Id {
    property_set_object(this, "traitCollection", traits);
    this
}

/// A new state of this class for a view.
pub(super) fn of_view(class: &str, view: Id) -> Id {
    let traits = runtime::send(view, "traitCollection", &[]);
    let state = runtime::send(runtime::class_named(class), "alloc", &[]);
    counted::autorelease(runtime::send(state, "initWithTraitCollection:", &[traits]))
}

// ----- Comparing -----

fn names(state: Id) -> Vec<&'static str> {
    let lists = CLASSES.iter().filter(|described| {
        let class = runtime::class_named(described.name);
        runtime::is_kind_of(state, class)
    });
    let lists = lists.flat_map(|described| described.properties);
    lists.map(|(name, _)| *name).collect()
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::lock().class_of(this);
    this == other || other != 0 && runtime::is_kind_of(other, class) && same_values(this, other, &names(this))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let flags = ["disabled", "highlighted", "selected", "focused", "editing", "expanded"];
    let flags = flags.iter().enumerate();
    flags.fold(0, |sum, (place, name)| sum | usize::from(is(this, name)) << place)
}

// ----- A program's own states -----

extern "C" fn custom(this: Id, _: Sel, key: Id) -> Id {
    match runtime::send(this, CUSTOM, &[]) {
        0 => 0,
        states => runtime::send(states, "objectForKey:", &[key]),
    }
}

extern "C" fn set_custom(this: Id, _: Sel, value: Id, key: Id) {
    let old = runtime::send(this, CUSTOM, &[]);
    let class = runtime::class_named("NSMutableDictionary");
    let states = match old {
        0 => runtime::send(class, "dictionary", &[]),
        old => runtime::send(class, "dictionaryWithDictionary:", &[old]),
    };
    if value == 0 {
        runtime::send(states, "removeObjectForKey:", &[key]);
    } else {
        runtime::send(states, "setObject:forKey:", &[value, key]);
    }
    property_set_object(this, CUSTOM, states);
}

// ----- What the looks depend on -----

fn is(state: Id, name: &str) -> bool {
    state != 0 && runtime::responds(state, name) && runtime::send(state, name, &[]) as u8 != 0
}

/// The marks of a state that change how something looks, as one number a configuration can keep.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(super) struct Marks(pub(super) u64);

impl Marks {
    const NAMES: [&'static str; 9] = [
        "disabled",
        "highlighted",
        "selected",
        "focused",
        "pinned",
        "editing",
        "expanded",
        "swiped",
        "reordering",
    ];

    pub(super) fn of(state: Id) -> Self {
        let names = Self::NAMES.iter().enumerate();
        let mut marks = names.fold(0, |sum, (place, name)| sum | u64::from(is(state, name)) << place);
        if state != 0 && runtime::responds(state, "cellDropState") {
            marks |= (runtime::send(state, "cellDropState", &[]) as u64) << Self::NAMES.len();
        }
        Marks(marks)
    }

    pub(super) fn has(self, name: &str) -> bool {
        let place = Self::NAMES.iter().position(|known| *known == name);
        place.is_some_and(|place| self.0 >> place & 1 == 1)
    }

    /// Whether something dragged would land in the cell.
    pub(super) fn takes_drop(self) -> bool {
        self.0 >> Self::NAMES.len() == 2
    }
}
