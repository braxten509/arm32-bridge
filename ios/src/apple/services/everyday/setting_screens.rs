//! Apple classes that only keep settings, as tables: the look of bars, and ways to put up a screen.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{
    EmptyList, Fill, Itself, Make, NoPlace, Nothing, Part, Real, Shared, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, Kind, BARE};

const NO: isize = 0;
const YES: isize = 1;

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
        name: "UIPresentationController",
        properties: &[
            ("presentingViewController", Strong),
            ("presentedViewController", Weak),
            ("delegate", Weak),
            ("overrideTraitCollection", Copied),
            ("containerView", Weak),
        ],
        of_object: &[
            (
                "initWithPresentedViewController:presentingViewController:",
                Fill(&["presentedViewController", "presentingViewController"]),
            ),
            ("presentationStyle", Whole(-1)),
            ("adaptivePresentationStyle", Whole(-1)),
            ("shouldPresentInFullscreen", Whole(YES)),
            ("shouldRemovePresentersView", Whole(NO)),
            ("frameOfPresentedViewInContainerView", NoPlace),
            ("containerViewWillLayoutSubviews", Nothing),
            ("containerViewDidLayoutSubviews", Nothing),
            ("presentationTransitionWillBegin", Nothing),
            ("presentationTransitionDidEnd:", Nothing),
            ("dismissalTransitionWillBegin", Nothing),
            ("dismissalTransitionDidEnd:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIPopoverPresentationController",
        parent: "UIPresentationController",
        properties: &[
            ("permittedArrowDirections", Kind::Whole(15)),
            ("sourceView", Strong),
            ("barButtonItem", Strong),
            ("backgroundColor", Copied),
            ("passthroughViews", Copied),
            ("canOverlapSourceViewRect", Flag(false)),
        ],
        of_object: &[
            ("arrowDirection", Whole(0)),
            ("setSourceRect:", Nothing),
            ("sourceRect", NoPlace),
        ],
        ..BARE
    },
    Described {
        name: "UIPercentDrivenInteractiveTransition",
        properties: &[
            ("completionSpeed", Kind::Real(1.0)),
            ("completionCurve", Kind::Whole(0)),
            ("wantsInteractiveStart", Flag(true)),
            ("timingCurve", Strong),
        ],
        of_object: &[
            ("duration", Real(0.0)),
            ("percentComplete", Real(0.0)),
            ("updateInteractiveTransition:", Nothing),
            ("cancelInteractiveTransition", Nothing),
            ("finishInteractiveTransition", Nothing),
            ("pauseInteractiveTransition", Nothing),
            ("startInteractiveTransition:", Nothing),
        ],
        ..BARE
    },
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
