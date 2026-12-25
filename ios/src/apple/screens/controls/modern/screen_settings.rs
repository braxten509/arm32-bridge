//! Settings and answers later systems gave views, view controllers, the app and the screen.
//!
//! Used by `super::register`. Uses `shared::{described, object, properties}`,
//! `screens::controls::Insets` and `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, and the few methods a table can't say.

use crate::apple::screens::controls::helpers::{call_block_later, call_block_later_releasing, insets_property};
use crate::apple::services::extras;
use crate::apple::shared::described::Answer::{EmptyList, Itself, Nothing, Real, Whole};
use crate::apple::shared::described::Kind::{self, Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSFeatureUnsupportedError`.
const UNSUPPORTED: isize = 3328;

const VIEWS: &[Described] = &[
    Described {
        name: "UIResponder",
        properties: &[("userActivity", Strong)],
        of_object: &[
            ("inputView", Nothing),
            ("inputAccessoryView", Nothing),
            ("inputViewController", Nothing),
            ("inputAccessoryViewController", Nothing),
            ("textInputMode", Nothing),
            ("inputAssistantItem", Nothing),
            ("reloadInputViews", Nothing),
            ("keyCommands", Nothing),
            ("editingInteractionConfiguration", Whole(1)),
            ("touchesEstimatedPropertiesUpdated:", Nothing),
            ("pressesBegan:withEvent:", Nothing),
            ("pressesChanged:withEvent:", Nothing),
            ("pressesEnded:withEvent:", Nothing),
            ("pressesCancelled:withEvent:", Nothing),
            ("updateUserActivityState:", Nothing),
            ("restoreUserActivityState:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIView",
        properties: &[
            ("overrideUserInterfaceStyle", Kind::Whole(0)),
            ("largeContentTitle", Copied),
            ("largeContentImage", Strong),
            ("showsLargeContentViewer", Flag(false)),
            ("scalesLargeContentImage", Flag(false)),
            ("accessibilityIgnoresInvertColors", Flag(false)),
            ("focusGroupIdentifier", Copied),
            ("minimumContentSizeCategory", Copied),
            ("maximumContentSizeCategory", Copied),
        ],
        of_class: &[("inheritedAnimationDuration", Real(0.0))],
        of_object: &[
            ("canBecomeFocused", Nothing),
            ("isFocused", Nothing),
            ("updateTraitsIfNeeded", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIWindow",
        properties: &[("canResizeToFitContent", Flag(false))],
        of_object: &[("canBecomeKeyWindow", Whole(1))],
        ..BARE
    },
    Described {
        name: "UIScreen",
        of_object: &[
            ("calibratedLatency", Real(0.0)),
            ("focusedView", Nothing),
            ("focusedItem", Nothing),
            ("currentEDRHeadroom", Real(1.0)),
            ("potentialEDRHeadroom", Real(1.0)),
            ("wantsSoftwareDimming", Nothing),
            ("setWantsSoftwareDimming:", Nothing),
        ],
        ..BARE
    },
];

const CONTROLLERS: &[Described] = &[
    Described {
        name: "UIViewController",
        properties: &[
            ("transitioningDelegate", Weak),
            ("overrideUserInterfaceStyle", Kind::Whole(0)),
            ("modalInPresentation", Flag(false)),
            ("extendedLayoutIncludesOpaqueBars", Flag(false)),
            ("automaticallyAdjustsScrollViewInsets", Flag(true)),
            ("restoresFocusAfterTransition", Flag(true)),
            ("viewRespectsSystemMinimumLayoutMargins", Flag(true)),
            ("performsActionsWhilePresentingModally", Flag(true)),
            ("focusGroupIdentifier", Copied),
            ("subtitle", Copied),
        ],
        of_object: &[
            ("preferredStatusBarUpdateAnimation", Whole(1)),
            ("targetViewControllerForAction:sender:", Nothing),
            ("childViewControllerForStatusBarStyle", Nothing),
            ("childViewControllerForStatusBarHidden", Nothing),
            ("childViewControllerForHomeIndicatorAutoHidden", Nothing),
            ("childViewControllerForScreenEdgesDeferringSystemGestures", Nothing),
            ("childViewControllerForPointerLock", Nothing),
            ("prefersHomeIndicatorAutoHidden", Nothing),
            ("preferredScreenEdgesDeferringSystemGestures", Nothing),
            ("prefersPointerLocked", Nothing),
            ("viewSafeAreaInsetsDidChange", Nothing),
            ("viewLayoutMarginsDidChange", Nothing),
            ("viewIsAppearing:", Nothing),
            ("popoverPresentationController", Nothing),
            ("presentationController", Nothing),
            ("activePresentationController", Nothing),
            ("sheetPresentationController", Nothing),
            ("transitionCoordinator", Nothing),
            ("willTransitionToTraitCollection:withTransitionCoordinator:", Nothing),
            ("setOverrideTraitCollection:forChildViewController:", Nothing),
            ("overrideTraitCollectionForChildViewController:", Nothing),
            ("extensionContext", Nothing),
            ("unwindForSegue:towardsViewController:", Nothing),
            ("contentScrollViewForEdge:", Nothing),
            ("setContentScrollView:forEdge:", Nothing),
            ("preferredFocusEnvironments", EmptyList),
            ("setNeedsFocusUpdate", Nothing),
            ("updateFocusIfNeeded", Nothing),
            ("setNeedsUserInterfaceAppearanceUpdate", Nothing),
            ("preferredUserInterfaceStyle", Nothing),
            ("registerForPreviewingWithDelegate:sourceView:", Nothing),
            ("unregisterForPreviewingWithContext:", Nothing),
            ("previewActionItems", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "UINavigationController",
        properties: &[
            ("hidesBarsOnSwipe", Flag(false)),
            ("hidesBarsOnTap", Flag(false)),
            ("hidesBarsWhenKeyboardAppears", Flag(false)),
            ("hidesBarsWhenVerticallyCompact", Flag(false)),
        ],
        // Swiping back is not there, so neither is what notices it.
        of_object: &[
            ("interactivePopGestureRecognizer", Nothing),
            ("barHideOnTapGestureRecognizer", Nothing),
            ("barHideOnSwipeGestureRecognizer", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIAlertController",
        properties: &[("severity", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "UIApplication",
        properties: &[
            ("shortcutItems", Copied),
            ("applicationSupportsShakeToEdit", Flag(true)),
        ],
        of_object: &[
            ("isProtectedDataAvailable", Whole(1)),
            ("userInterfaceLayoutDirection", Whole(0)),
            ("setScheduledLocalNotifications:", Nothing),
            ("supportsAlternateIcons", Whole(0)),
            ("alternateIconName", Nothing),
            ("extendStateRestoration", Nothing),
            ("completeStateRestoration", Nothing),
            ("ignoreSnapshotOnNextApplicationLaunch", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIWindowScene",
        properties: &[("userActivity", Strong)],
        of_object: &[
            ("effectiveGeometry", Itself),
            ("isInterfaceOrientationLocked", Nothing),
            ("isFullScreen", Whole(1)),
            ("pointerLockState", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UITraitCollection",
        of_object: &[("activeAppearance", Whole(1)), ("sceneCaptureState", Whole(0))],
        ..BARE
    },
];

pub(super) fn register() {
    extend(VIEWS);
    extend(CONTROLLERS);
    methods(
        runtime::class_named("UIViewController"),
        &[
            ("loadViewIfNeeded", load_view_if_needed as usize),
            ("viewIfLoaded", view_if_loaded as usize),
            ("showViewController:sender:", show as usize),
            ("showDetailViewController:sender:", show_detail as usize),
            ("additionalSafeAreaInsets", extra_insets as usize),
            ("setAdditionalSafeAreaInsets:", set_extra_insets as usize),
            ("systemMinimumLayoutMargins", least_margins as usize),
            ("viewWillTransitionToSize:withTransitionCoordinator:", new_size as usize),
        ],
    );
    methods(
        runtime::class_named("UINavigationController"),
        &[("showViewController:sender:", push as usize)],
    );
    methods(
        runtime::class_named("UIApplication"),
        &[("setAlternateIconName:completionHandler:", set_icon as usize)],
    );
}

insets_property!(extra_insets, set_extra_insets, "additionalSafeAreaInsets");
insets_property!(least_margins, _set_least_margins, "systemMinimumLayoutMargins");

extern "C" fn load_view_if_needed(this: Id, _: Sel) {
    runtime::send(this, "view", &[]);
}

extern "C" fn view_if_loaded(this: Id, _: Sel) -> Id {
    if runtime::send(this, "isViewLoaded", &[]) & 0xFF == 0 {
        return 0;
    }
    runtime::send(this, "view", &[])
}

/// The nearest navigation controller pushes it; without one it is presented.
extern "C" fn show(this: Id, _: Sel, shown: Id, sender: Id) {
    let around = runtime::send(this, "navigationController", &[]);
    if around != 0 && around != this {
        runtime::send(around, "showViewController:sender:", &[shown, sender]);
    } else {
        show_detail(this, 0, shown, sender);
    }
}

extern "C" fn show_detail(this: Id, _: Sel, shown: Id, _sender: Id) {
    runtime::send(this, "presentViewController:animated:completion:", &[shown, 1, 0]);
}

extern "C" fn push(this: Id, _: Sel, shown: Id, _sender: Id) {
    runtime::send(this, "pushViewController:animated:", &[shown, 1]);
}

/// A controller hands the news on to those inside it.
extern "C" fn new_size(this: Id, selector: Sel, width: f64, height: f64, coordinator: Id) {
    let children = runtime::send(this, "childViewControllers", &[]);
    if children == 0 {
        return;
    }
    for child in crate::apple::core_data::collections::array_items(children) {
        if let Some(found) = runtime::imp_for(child, selector) {
            let tell: extern "C" fn(Id, Sel, f64, f64, Id) = unsafe { std::mem::transmute(found) };
            tell(child, selector, width, height, coordinator);
        }
    }
}

/// The game's icon belongs to the phone's launcher here; the default one (nil) is what it has.
extern "C" fn set_icon(_: Id, _: Sel, name: Id, completion: usize) {
    if name == 0 {
        return call_block_later(completion, [0; 3]);
    }
    let error = extras::error("NSCocoaErrorDomain", UNSUPPORTED, "Other icons aren't available.");
    call_block_later_releasing(completion, [error, 0, 0], vec![error]);
}
