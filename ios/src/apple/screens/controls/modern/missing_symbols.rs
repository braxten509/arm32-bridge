//! Missing UIKit C functions, string/priority constants, and `NSObject` accessibility blocks.
//!
//! Used by `super::register` and `crate::apple::screens::register_late`. Registers accessibility
//! block properties on `NSObject` plus missing UIKit C functions and constant symbols.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared::described`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `ACCESSIBILITY_BLOCKS` table, `register`, `register_symbols`, and UIKit
//! C helper functions (`UIEventButtonMaskForButtonNumber`, weight converters, and HEIC).

use crate::apple::core_data::string;
use crate::apple::shared::described::Answer::Nothing;
use crate::apple::shared::described::Kind::{Copied, Weak};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const ACCESSIBILITY_BLOCKS: Described = Described {
    name: "NSObject",
    properties: &[
        ("accessibilityActivateBlock", Copied),
        ("accessibilityActivationPointBlock", Copied),
        ("accessibilityAttributedHintBlock", Copied),
        ("accessibilityAttributedLabelBlock", Copied),
        ("accessibilityAttributedUserInputLabelsBlock", Copied),
        ("accessibilityAttributedValueBlock", Copied),
        ("accessibilityContainerTypeBlock", Copied),
        ("accessibilityCustomActionsBlock", Copied),
        ("accessibilityCustomRotorsBlock", Copied),
        ("accessibilityDecrementBlock", Copied),
        ("accessibilityElementsBlock", Copied),
        ("accessibilityElementsHiddenBlock", Copied),
        ("accessibilityFrameBlock", Copied),
        ("accessibilityHeaderElementsBlock", Copied),
        ("accessibilityHintBlock", Copied),
        ("accessibilityIdentifierBlock", Copied),
        ("accessibilityIncrementBlock", Copied),
        ("accessibilityLabelBlock", Copied),
        ("accessibilityLanguageBlock", Copied),
        ("accessibilityMagicTapBlock", Copied),
        ("accessibilityNavigationStyleBlock", Copied),
        ("accessibilityNextTextNavigationElement", Weak),
        ("accessibilityNextTextNavigationElementBlock", Copied),
        ("accessibilityPathBlock", Copied),
        ("accessibilityPerformEscapeBlock", Copied),
        ("accessibilityPreviousTextNavigationElement", Weak),
        ("accessibilityPreviousTextNavigationElementBlock", Copied),
        ("accessibilityRespondsToUserInteractionBlock", Copied),
        ("accessibilityShouldGroupAccessibilityChildrenBlock", Copied),
        ("accessibilityTextInputResponder", Weak),
        ("accessibilityTextInputResponderBlock", Copied),
        ("accessibilityTextualContextBlock", Copied),
        ("accessibilityTraitsBlock", Copied),
        ("accessibilityUserInputLabelsBlock", Copied),
        ("accessibilityValueBlock", Copied),
        ("accessibilityViewIsModalBlock", Copied),
        ("automationElements", Copied),
        ("automationElementsBlock", Copied),
        ("isAccessibilityElementBlock", Copied),
    ],
    of_object: &[
        ("accessibilityAssistiveTechnologyFocusedIdentifiers", Nothing),
        ("accessibilityHitTest:withEvent:", Nothing),
        ("accessibilityZoomInAtPoint:", Nothing),
        ("accessibilityZoomOutAtPoint:", Nothing),
    ],
    ..BARE
};

/// Registers `NSObject` accessibility block extensions.
pub(super) fn register() {
    extend(std::slice::from_ref(&ACCESSIBILITY_BLOCKS));
}

const STRING_CONSTANTS: &[(&str, &str)] = &[
    ("UIActionNewFromPasteboard", "com.apple.action.newFromPasteboard"),
    (
        "UIApplicationSystemPrefersReducedResourceUsageDidChangeNotification",
        "UIApplicationSystemPrefersReducedResourceUsageDidChangeNotification",
    ),
    (
        "UIDocumentDidMoveToWritableLocationNotification",
        "UIDocumentDidMoveToWritableLocationNotification",
    ),
    (
        "UIDocumentDidMoveToWritableLocationOldURLKey",
        "UIDocumentDidMoveToWritableLocationOldURLKey",
    ),
    ("UIMenuFindPanel", "com.apple.menu.find-panel"),
    ("UIMenuNewItem", "com.apple.menu.new-item"),
    ("UIPasteboardOptionConcealed", "UIPasteboardOptionConcealed"),
    ("UITextContentTypeCellularIMEI1", "cellular-imei-1"),
    ("UITextContentTypeCellularIMEI2", "cellular-imei-2"),
    ("UITextContentTypeCellularNAL", "cellular-nal"),
    (
        "UIWindowSceneSessionRoleAssistiveAccessApplication",
        "UIWindowSceneSessionRoleAssistiveAccessApplication",
    ),
    (
        "UIWindowSceneSessionRoleCameraCaptureAccessory",
        "UIWindowSceneSessionRoleCameraCaptureAccessory",
    ),
];

/// Registers missing UIKit C functions and constant symbols.
pub(super) fn register_symbols(registry: &mut Registry) {
    registry.function("UIImageHEICRepresentation", image_heic_representation as usize);
    registry.function(
        "UIWritingToolsCoordinatorTextAnimationDebugDescription",
        writing_tools_animation_description as usize,
    );

    for &(symbol_name, value) in STRING_CONSTANTS {
        let cell: &'static Id = Box::leak(Box::new(string::make(value)));
        registry.data(symbol_name, cell as *const Id as usize);
    }

    for &(symbol_name, value) in &[
        ("UIBarButtonItemVisibilityPriorityLow", -1000.0f64),
        ("UIBarButtonItemVisibilityPriorityStandard", 0.0f64),
        ("UIBarButtonItemVisibilityPriorityHigh", 1000.0f64),
    ] {
        let cell: &'static f64 = Box::leak(Box::new(value));
        registry.data(symbol_name, cell as *const f64 as usize);
    }
}

extern "C" fn image_heic_representation(_image: Id) -> Id {
    // HEIC encoding is not bundled; returning nil matches Apple's documented failure result.
    0
}

extern "C" fn writing_tools_animation_description(animation: isize) -> Id {
    let label = match animation {
        0 => "default",
        1 => "anticipate",
        2 => "replacement",
        _ => "unknown",
    };
    string::hand_out(label)
}
