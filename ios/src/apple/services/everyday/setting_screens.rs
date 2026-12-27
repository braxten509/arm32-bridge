//! Apple classes that only keep settings, as tables: the look of bars, and ways to put up a screen.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{EmptyList, Itself, Make, Nothing, Part, Shared, Whole};
use crate::apple::shared::described::Kind::{Copied, Strong, Weak};
use crate::apple::shared::described::{describe, Described, Kind, BARE};

const NO: isize = 0;

pub(super) fn register() {
    for table in [BARS, SCREENS] {
        describe(table);
    }
}

/// The looks of bars since iOS 13. Bars here keep their own look.
const BARS: &[Described] = &[
    Described {
        name: "UIBarButtonItemStateAppearance",
        properties: &[
            ("titleTextAttributes", Copied),
            ("backgroundImage", Strong),
            (
                "backgroundImagePositionAdjustment",
                Kind::Pair("backgroundImageVerticalAdjustment"),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UIBarButtonItemAppearance",
        of_object: &[
            ("initWithStyle:", Itself),
            ("configureWithDefaultForStyle:", Nothing),
            ("normal", Part("UIBarButtonItemStateAppearance")),
            ("highlighted", Part("UIBarButtonItemStateAppearance")),
            ("disabled", Part("UIBarButtonItemStateAppearance")),
            ("focused", Part("UIBarButtonItemStateAppearance")),
        ],
        ..BARE
    },
    Described {
        name: "UITabBarItemStateAppearance",
        properties: &[
            ("titleTextAttributes", Copied),
            ("iconColor", Strong),
            ("badgeBackgroundColor", Strong),
            ("badgeTextAttributes", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UITabBarItemAppearance",
        of_object: &[
            ("initWithStyle:", Itself),
            ("configureWithDefaultForStyle:", Nothing),
            ("normal", Part("UITabBarItemStateAppearance")),
            ("selected", Part("UITabBarItemStateAppearance")),
            ("disabled", Part("UITabBarItemStateAppearance")),
            ("focused", Part("UITabBarItemStateAppearance")),
        ],
        ..BARE
    },
    Described {
        name: "UIBarAppearance",
        properties: &[
            ("backgroundEffect", Copied),
            ("backgroundColor", Strong),
            ("backgroundImage", Strong),
            ("backgroundImageContentMode", Kind::Whole(0)),
            ("shadowColor", Strong),
            ("shadowImage", Strong),
        ],
        of_object: &[
            ("initWithIdiom:", Itself),
            ("initWithBarAppearance:", Itself),
            ("configureWithDefaultBackground", Nothing),
            ("configureWithOpaqueBackground", Nothing),
            ("configureWithTransparentBackground", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UINavigationBarAppearance",
        parent: "UIBarAppearance",
        properties: &[("titleTextAttributes", Copied), ("largeTitleTextAttributes", Copied)],
        of_object: &[
            ("buttonAppearance", Part("UIBarButtonItemAppearance")),
            ("doneButtonAppearance", Part("UIBarButtonItemAppearance")),
            ("backButtonAppearance", Part("UIBarButtonItemAppearance")),
            ("setButtonAppearance:", Nothing),
            ("setDoneButtonAppearance:", Nothing),
            ("setBackButtonAppearance:", Nothing),
            ("setBackIndicatorImage:transitionMaskImage:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIToolbarAppearance",
        parent: "UIBarAppearance",
        of_object: &[
            ("buttonAppearance", Part("UIBarButtonItemAppearance")),
            ("doneButtonAppearance", Part("UIBarButtonItemAppearance")),
        ],
        ..BARE
    },
    Described {
        name: "UITabBarAppearance",
        parent: "UIBarAppearance",
        properties: &[
            ("selectionIndicatorTintColor", Strong),
            ("selectionIndicatorImage", Strong),
        ],
        of_object: &[
            ("stackedLayoutAppearance", Part("UITabBarItemAppearance")),
            ("inlineLayoutAppearance", Part("UITabBarItemAppearance")),
            ("compactInlineLayoutAppearance", Part("UITabBarItemAppearance")),
        ],
        ..BARE
    },
];

const SCREENS: &[Described] = &[
    Described {
        name: "UIPrintInteractionController",
        properties: &[
            ("printInfo", Strong),
            ("delegate", Weak),
            ("printingItem", Copied),
            ("printingItems", Copied),
            ("printFormatter", Strong),
            ("printPageRenderer", Strong),
        ],
        of_class: &[
            ("isPrintingAvailable", Whole(NO)),
            ("sharedPrintController", Shared),
            ("canPrintURL:", Whole(NO)),
            ("canPrintData:", Whole(NO)),
            ("printableUTIs", EmptyList),
        ],
        of_object: &[
            ("presentAnimated:completionHandler:", Whole(NO)),
            ("presentFromRect:inView:animated:completionHandler:", Whole(NO)),
            ("presentFromBarButtonItem:animated:completionHandler:", Whole(NO)),
            ("dismissAnimated:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "NSFileCoordinator",
        properties: &[("purposeIdentifier", Copied)],
        of_class: &[
            ("addFilePresenter:", Nothing),
            ("removeFilePresenter:", Nothing),
            ("filePresenters", EmptyList),
        ],
        of_object: &[("initWithFilePresenter:", Itself), ("cancel", Nothing)],
        ..BARE
    },
    Described {
        name: "CAValueFunction",
        properties: &[("name", Copied)],
        of_class: &[("functionWithName:", Make(&["name"]))],
        ..BARE
    },
];
