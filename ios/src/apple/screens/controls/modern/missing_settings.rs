//! Missing UIKit settings for controls, scenes, bars, and view controllers.
//!
//! Used by `super::register`. Makes the small classes that hold such settings, and extends existing
//! UIKit classes with modern properties via `shared::described`.
//!
//! Uses `crate::apple::shared::described`.
//!
//! Main parts, in order: the `CLASSES` and `EXTENSIONS` tables and `register`.

use crate::apple::shared::described::Answer::{
    Fill, Itself, Make, NoPlace, Nothing, Part, Shared, Whole as WholeAnswer,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};

/// Whole classes.
const CLASSES: &[Described] = &[
    Described {
        name: "UIActivityCollaborationModeRestriction",
        properties: &[
            ("disabledMode", Whole(0)),
            ("alertTitle", Copied),
            ("alertMessage", Copied),
            ("alertDismissButtonTitle", Copied),
            ("alertRecoverySuggestionButtonTitle", Copied),
            ("alertRecoverySuggestionButtonLaunchURL", Strong),
        ],
        of_object: &[
            ("initWithDisabledMode:", Fill(&["disabledMode"])),
            (
                "initWithDisabledMode:alertTitle:alertMessage:",
                Fill(&["disabledMode", "alertTitle", "alertMessage"]),
            ),
            (
                "initWithDisabledMode:alertTitle:alertMessage:alertDismissButtonTitle:",
                Fill(&["disabledMode", "alertTitle", "alertMessage", "alertDismissButtonTitle"]),
            ),
            (
                "initWithDisabledMode:alertTitle:alertMessage:alertDismissButtonTitle:alertRecoverySuggestionButtonTitle:alertRecoverySuggestionButtonLaunchURL:",
                Fill(&[
                    "disabledMode",
                    "alertTitle",
                    "alertMessage",
                    "alertDismissButtonTitle",
                    "alertRecoverySuggestionButtonTitle",
                    "alertRecoverySuggestionButtonLaunchURL",
                ]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UIBarMinimization",
        properties: &[
            ("minimizationBehavior", Whole(0)),
            ("restorationBehavior", Whole(0)),
            ("safeAreaAdjustment", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIFocusMovementHint",
        of_object: &[
            ("movementDirection", NoPlace),
            ("interactionTransform", NoPlace),
            ("perspectiveTransform", NoPlace),
        ],
        ..BARE
    },
    Described {
        name: "UIHingeInteraction",
        of_object: &[("initWithUpdateHandler:", Itself)],
        ..BARE
    },
    Described {
        name: "UIHingeInteractionUpdate",
        properties: &[("hinge", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIPrinterDestination",
        properties: &[("txtRecord", Copied)],
        ..BARE
    },
    Described {
        name: "UISceneClosureConfirmation",
        of_class: &[("confirmationWithTitle:message:actions:", Shared)],
        ..BARE
    },
    Described {
        name: "UISplitArrangementDimension",
        of_class: &[
            ("automaticDimension", Shared),
            ("intrinsicDimension", Shared),
            ("fractionalDimension:", Shared),
        ],
        ..BARE
    },
    Described {
        name: "UISplitArrangementViewProperties",
        properties: &[("layoutPriority", Real(0.0))],
        ..BARE
    },
    Described {
        name: "UIViewReservedRegionKind",
        of_class: &[("divisionRegionKind", Shared), ("occlusionRegionKind", Shared)],
        ..BARE
    },
    Described {
        name: "UIZoomTransitionOptions",
        properties: &[("dimmingColor", Strong), ("dimmingVisualEffect", Strong)],
        ..BARE
    },
];

const EXTENSIONS: &[Described] = &[
    Described {
        name: "NSCollectionLayoutAnchor",
        properties: &[("absoluteOffset", Flag(false))],
        ..BARE
    },
    Described {
        name: "NSItemProvider",
        properties: &[("teamData", Copied)],
        of_object: &[("preferredPresentationSize", NoPlace)],
        ..BARE
    },
    Described {
        name: "UIAccessibilityElement",
        of_object: &[("accessibilityFrameInContainerSpace", NoPlace)],
        ..BARE
    },
    Described {
        name: "UIAction",
        of_class: &[("captureTextFromCameraActionForResponder:identifier:", Make(&["", "identifier"]))],
        ..BARE
    },
    Described {
        name: "UIActivityViewController",
        properties: &[("excludedActivitySectionTypes", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIApplication",
        of_object: &[
            ("defaultStatusForCategory:error:", Nothing),
            ("registerObjectForStateRestoration:restorationIdentifier:", Nothing),
            ("systemPrefersReducedResourceUsage", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIArrangementViewController",
        of_object: &[
            ("setViewController:forPlacement:", Nothing),
            ("updateArrangement:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIBarButtonItemGroup",
        of_class: &[("groupWithFixedSpace", Shared)],
        ..BARE
    },
    Described {
        name: "UIBarItem",
        properties: &[("largeContentSizeImage", Strong)],
        ..BARE
    },
    Described {
        name: "UIButton",
        properties: &[("held", Flag(false)), ("hovered", Flag(false))],
        of_object: &[("behavioralStyle", WholeAnswer(0))],
        ..BARE
    },
    Described {
        name: "UIButtonConfiguration",
        properties: &[("symbolContentTransition", Strong)],
        ..BARE
    },
    Described {
        name: "UICellConfigurationState",
        properties: &[("reordering", Flag(false)), ("swiped", Flag(false))],
        ..BARE
    },
    Described {
        name: "UICollectionViewLayout",
        of_object: &[(
            "invalidationContextForEndingInteractiveMovementOfItemsToFinalIndexPaths:previousIndexPaths:movementCancelled:",
            Part("UICollectionViewLayoutInvalidationContext"),
        )],
        ..BARE
    },
    Described {
        name: "UIContextMenuConfiguration",
        properties: &[("allowsTypeSelect", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIControl",
        of_object: &[("effectiveContentHorizontalAlignment", WholeAnswer(0))],
        ..BARE
    },
    Described {
        name: "UICornerConfiguration",
        of_class: &[
            ("configurationWithUniformBottomRadius:topLeftRadius:topRightRadius:", Shared),
            ("configurationWithUniformRightRadius:topLeftRadius:bottomLeftRadius:", Shared),
        ],
        ..BARE
    },
    Described {
        name: "UIDeferredMenuElement",
        of_class: &[("elementUsingFocusWithIdentifier:shouldCacheItems:", Shared)],
        ..BARE
    },
    Described {
        name: "UIDocumentBrowserViewController",
        properties: &[("contentTypesForRecentDocuments", Copied)],
        ..BARE
    },
    Described {
        name: "UIDragInteraction",
        properties: &[
            ("allowsPointerDragBeforeLiftDelay", Flag(true)),
            ("liftBehavior", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIDragItem",
        of_object: &[("setNeedsDropPreviewUpdate", Nothing)],
        ..BARE
    },
    Described {
        name: "UIDropProposal",
        properties: &[("precise", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIFindSession",
        properties: &[
            ("allowsReplacement", Flag(false)),
            ("allowsReplacementForCurrentlyHighlightedResult", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UIFontPickerViewControllerConfiguration",
        of_class: &[("filterPredicateForFilteredLanguages:", Nothing)],
        ..BARE
    },
    Described {
        name: "UIGraphicsImageRendererFormat",
        properties: &[("supportsHighDynamicRange", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIGraphicsRenderer",
        of_class: &[
            ("rendererContextClass", Nothing),
            ("contextWithFormat:", Nothing),
            ("prepareCGContext:withRendererContext:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIImagePickerController",
        properties: &[("imageExportPreset", Whole(0)), ("videoExportPreset", Copied)],
        ..BARE
    },
    Described {
        name: "UIImageView",
        properties: &[
            ("preferredImageDynamicRange", Whole(0)),
            ("imageDynamicRange", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UILocalNotification",
        properties: &[("regionTriggersOnce", Flag(true))],
        ..BARE
    },
    Described {
        name: "UIMessageConversationContext",
        properties: &[("junk", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIMessageConversationEntry",
        properties: &[("dataKind", Whole(0)), ("wasSentBySelf", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIMutableUserNotificationAction",
        properties: &[
            ("authenticationRequired", Flag(false)),
            ("destructive", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UINavigationBar",
        properties: &[("currentNSToolbarSection", Whole(0))],
        of_object: &[("behavioralStyle", WholeAnswer(0))],
        ..BARE
    },
    Described {
        name: "UINavigationController",
        properties: &[("barContainerBehavior", Whole(0))],
        of_object: &[("interactiveContentPopGestureRecognizer", Nothing)],
        ..BARE
    },
    Described {
        name: "UIOverlayArrangement",
        properties: &[("defaultViewProperties", Strong)],
        of_class: &[("overlayArrangement", Shared)],
        of_object: &[("setViewProperties:forPlacement:", Nothing)],
        ..BARE
    },
    Described {
        name: "UIPanGestureRecognizer",
        properties: &[("allowedScrollTypesMask", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIPrintFormatter",
        properties: &[("requiresMainThread", Flag(true))],
        ..BARE
    },
    Described {
        name: "UIResponder",
        properties: &[("touchBar", Strong)],
        of_object: &[
            ("captureTextFromCamera:", Nothing),
            ("makeTouchBar", Nothing),
            ("providerForDeferredMenuElement:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIScene",
        properties: &[("destructionConditions", Copied)],
        of_object: &[("systemProtectionManager", Part("UISceneSystemProtectionManager"))],
        ..BARE
    },
    Described {
        name: "UISceneConnectionOptions",
        properties: &[
            ("cloudKitShareMetadata", Strong),
            ("sceneAccessoryUserInfo", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIScreen",
        of_object: &[
            ("overscanCompensationInsets", NoPlace),
            ("referenceDisplayModeStatus", WholeAnswer(0)),
            ("supportsFocus", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UISearchBar",
        properties: &[("lookToDictateEnabled", Flag(false))],
        ..BARE
    },
    Described {
        name: "UISearchController",
        properties: &[("ignoresSearchSuggestionsForSearchBarPlacementStacked", Flag(false))],
        ..BARE
    },
    Described {
        name: "UISearchSuggestionItem",
        properties: &[
            ("localizedSuggestion", Copied),
            ("localizedAttributedSuggestion", Copied),
            ("localizedDescription", Copied),
            ("iconImage", Strong),
        ],
        of_class: &[
            (
                "suggestionWithLocalizedSuggestion:descriptionString:",
                Make(&["localizedSuggestion", "localizedDescription"]),
            ),
            (
                "suggestionWithLocalizedSuggestion:descriptionString:iconImage:",
                Make(&["localizedSuggestion", "localizedDescription", "iconImage"]),
            ),
            (
                "suggestionWithLocalizedAttributedSuggestion:",
                Make(&["localizedAttributedSuggestion"]),
            ),
            (
                "suggestionWithLocalizedAttributedSuggestion:descriptionString:",
                Make(&["localizedAttributedSuggestion", "localizedDescription"]),
            ),
            (
                "suggestionWithLocalizedAttributedSuggestion:descriptionString:iconImage:",
                Make(&["localizedAttributedSuggestion", "localizedDescription", "iconImage"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UISlider",
        of_object: &[("behavioralStyle", WholeAnswer(0))],
        ..BARE
    },
    Described {
        name: "UISplitArrangement",
        properties: &[("defaultViewProperties", Strong)],
        of_class: &[("splitArrangement", Shared)],
        of_object: &[("setViewProperties:forPlacement:", Nothing)],
        ..BARE
    },
    Described {
        name: "UITab",
        properties: &[("hasVisiblePlacement", Flag(true))],
        ..BARE
    },
    Described {
        name: "UITabBarControllerSidebar",
        of_object: &[("scrollToTarget:animated:", Nothing)],
        ..BARE
    },
    Described {
        name: "UITabGroup",
        properties: &[
            ("displayOrder", Whole(0)),
            ("collapsedByDefault", Flag(false)),
            ("sidebarDestination", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UITabSidebarItem",
        of_class: &[("itemFromRequest:", Shared)],
        ..BARE
    },
    Described {
        name: "UITableView",
        properties: &[("separatorEffect", Strong)],
        ..BARE
    },
    Described {
        name: "UITapGestureRecognizer",
        properties: &[("buttonMaskRequired", Whole(1))],
        ..BARE
    },
    Described {
        name: "UIUserNotificationAction",
        properties: &[
            ("authenticationRequired", Flag(false)),
            ("destructive", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UIView",
        properties: &[("focusGroupPriority", Whole(0))],
        ..BARE
    },
    Described {
        name: "UIViewConfigurationState",
        properties: &[("disabled", Flag(false)), ("pinned", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIViewController",
        properties: &[
            ("modalInPresentation", Flag(false)),
            ("preferredTransition", Strong),
            ("preferredVerticalBarBehavior", Whole(0)),
            ("interactionActivityTrackingBaseName", Copied),
        ],
        of_object: &[
            ("applicationFinishedRestoringState", Nothing),
            ("childViewControllerForInterfaceOrientationLock", Nothing),
            ("childViewControllerForPreferredVerticalBarBehavior", Nothing),
            ("childViewControllerForTouchBar", Nothing),
            ("collapseSecondaryViewController:forSplitViewController:", Nothing),
            ("separateSecondaryViewControllerForSplitViewController:", Nothing),
            ("registerSceneAccessory:", Part("UISceneAccessoryRegistration")),
            ("unregisterSceneAccessory:", Nothing),
            ("setNeedsTouchBarUpdate", Nothing),
            ("setNeedsUpdateOfVerticalBarConfiguration", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIViewPropertyAnimator",
        of_object: &[("flushUpdates", Nothing)],
        ..BARE
    },
    Described {
        name: "UIWebView",
        properties: &[
            ("paginationMode", Whole(0)),
            ("paginationBreakingMode", Whole(0)),
            ("pageLength", Real(0.0)),
            ("gapBetweenPages", Real(0.0)),
        ],
        ..BARE
    },
    Described {
        name: "UIWindow",
        of_object: &[("safeAreaAspectFitLayoutGuide", Part("UILayoutGuide"))],
        ..BARE
    },
    Described {
        name: "UIWindowScene",
        properties: &[
            ("activityItemsConfigurationSource", Weak),
            ("closureConfirmation", Strong),
        ],
        of_object: &[
            ("focusSystem", Nothing),
            ("screenshotService", Part("UIScreenshotService")),
            ("titlebar", Part("UITitlebar")),
            ("windowingBehaviors", Part("UISceneWindowingBehaviors")),
        ],
        ..BARE
    },
    Described {
        name: "UNNotificationResponse",
        properties: &[("targetScene", Weak)],
        ..BARE
    },
];

/// Registers all UIKit property extensions.
pub(super) fn register() {
    describe(CLASSES);
    extend(EXTENSIONS);
}
