//! Settings later systems gave controls, texts, lists and gestures, kept and answered.
//!
//! What only changes how a control looks on Apple's newest systems is remembered but not drawn.
//!
//! Used by `super::register`. Uses `shared::{described, object}`, `screens::controls::helpers` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, insets, batch updates of a list, and cell contents.

use crate::apple::screens::controls::helpers::{get_id, insets_property, Insets};
use crate::apple::shared::described::Answer::{Nothing, Whole};
use crate::apple::shared::described::Kind::{self, Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const NEW: &[Described] = &[Described {
    name: "NSTextContainer",
    properties: &[
        ("lineFragmentPadding", Kind::Real(5.0)),
        ("maximumNumberOfLines", Kind::Whole(0)),
        ("lineBreakMode", Kind::Whole(0)),
        ("size", Kind::Pair("height")),
        ("exclusionPaths", Copied),
        ("widthTracksTextView", Flag(false)),
        ("heightTracksTextView", Flag(false)),
        ("layoutManager", Weak),
    ],
    ..BARE
}];

const CONTROLS: &[Described] = &[
    Described {
        name: "UIControl",
        properties: &[("toolTip", Copied)],
        of_object: &[("isSymbolAnimationEnabled", Nothing)],
        ..BARE
    },
    Described {
        name: "UIButton",
        properties: &[
            ("role", Kind::Whole(0)),
            ("preferredMenuElementOrder", Kind::Whole(0)),
            ("pointerInteractionEnabled", Flag(false)),
            ("automaticallyUpdatesConfiguration", Flag(true)),
            ("configurationUpdateHandler", Copied),
        ],
        of_object: &[
            ("setNeedsUpdateConfiguration", Nothing),
            ("updateConfiguration", Nothing),
            ("subtitleLabel", Nothing),
            ("setPreferredSymbolConfiguration:forImageInState:", Nothing),
            ("preferredSymbolConfigurationForImageInState:", Nothing),
            ("currentPreferredSymbolConfiguration", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UILabel",
        properties: &[
            ("allowsDefaultTighteningForTruncation", Flag(false)),
            ("lineBreakStrategy", Kind::Whole(0)),
            ("adjustsFontForContentSizeCategory", Flag(false)),
            ("showsExpansionTextWhenTruncated", Flag(false)),
            ("preferredVibrancy", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIImageView",
        properties: &[
            ("preferredSymbolConfiguration", Strong),
            ("adjustsImageSizeForAccessibilityContentSizeCategory", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UITextField",
        properties: TYPING,
        of_object: &[("passwordRules", Nothing), ("setPasswordRules:", Nothing)],
        ..BARE
    },
    Described {
        name: "UITextView",
        properties: TYPING,
        of_object: &[
            ("usesStandardTextScaling", Nothing),
            ("setUsesStandardTextScaling:", Nothing),
            ("isFindInteractionEnabled", Nothing),
            ("setFindInteractionEnabled:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UISlider",
        properties: &[("preferredBehavioralStyle", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "UIProgressView",
        properties: &[("observedProgress", Strong)],
        ..BARE
    },
    Described {
        name: "UIPageControl",
        properties: &[
            ("backgroundStyle", Kind::Whole(0)),
            ("allowsContinuousInteraction", Flag(true)),
            ("preferredIndicatorImage", Strong),
            ("direction", Kind::Whole(0)),
        ],
        of_object: &[
            ("interactionState", Nothing),
            ("setIndicatorImage:forPage:", Nothing),
            ("indicatorImageForPage:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIGestureRecognizer",
        properties: &[
            ("name", Copied),
            ("allowedTouchTypes", Copied),
            ("allowedPressTypes", Copied),
            ("requiresExclusiveTouchType", Flag(true)),
        ],
        of_object: &[
            ("modifierFlags", Nothing),
            ("buttonMask", Nothing),
            ("ignoreTouch:forEvent:", Nothing),
            ("ignorePress:forEvent:", Nothing),
            ("canPreventGestureRecognizer:", Whole(1)),
            ("canBePreventedByGestureRecognizer:", Whole(1)),
            ("shouldRequireFailureOfGestureRecognizer:", Nothing),
            ("shouldBeRequiredToFailByGestureRecognizer:", Nothing),
            ("shouldReceiveEvent:", Whole(1)),
            ("pressesBegan:withEvent:", Nothing),
            ("pressesChanged:withEvent:", Nothing),
            ("pressesEnded:withEvent:", Nothing),
            ("pressesCancelled:withEvent:", Nothing),
        ],
        ..BARE
    },
];

const TYPING: &[(&str, Kind)] = &[
    ("textContentType", Copied),
    ("smartQuotesType", Kind::Whole(0)),
    ("smartDashesType", Kind::Whole(0)),
    ("smartInsertDeleteType", Kind::Whole(0)),
    ("inlinePredictionType", Kind::Whole(0)),
    ("adjustsFontForContentSizeCategory", Flag(false)),
];

const LISTS: &[Described] = &[
    Described {
        name: "UIScrollView",
        properties: &[
            ("automaticallyAdjustsScrollIndicatorInsets", Flag(true)),
            ("indexDisplayMode", Kind::Whole(0)),
            ("keyboardDismissMode", Kind::Whole(0)),
            ("allowsKeyboardScrolling", Flag(true)),
        ],
        of_object: &[
            ("adjustedContentInsetDidChange", Nothing),
            ("directionalPressGestureRecognizer", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UITableView",
        properties: &[
            ("prefetchDataSource", Weak),
            ("prefetchingEnabled", Flag(true)),
            ("dragDelegate", Weak),
            ("dropDelegate", Weak),
            ("dragInteractionEnabled", Flag(false)),
            ("estimatedRowHeight", Kind::Real(-1.0)),
            ("estimatedSectionHeaderHeight", Kind::Real(-1.0)),
            ("estimatedSectionFooterHeight", Kind::Real(-1.0)),
            ("sectionHeaderTopPadding", Kind::Real(0.0)),
            ("cellLayoutMarginsFollowReadableWidth", Flag(false)),
            ("insetsContentViewsToSafeArea", Flag(true)),
            ("remembersLastFocusedIndexPath", Flag(false)),
            ("selectionFollowsFocus", Flag(false)),
            ("fillerRowHeight", Kind::Real(0.0)),
            ("separatorInsetReference", Kind::Whole(0)),
            ("selfSizingInvalidation", Kind::Whole(1)),
        ],
        of_object: &[("hasUncommittedUpdates", Nothing)],
        ..BARE
    },
    Described {
        name: "UITableViewCell",
        properties: &[
            ("multipleSelectionBackgroundView", Strong),
            ("editingAccessoryType", Kind::Whole(0)),
            ("editingAccessoryView", Strong),
            ("showsReorderControl", Flag(false)),
            ("shouldIndentWhileEditing", Flag(true)),
            ("indentationWidth", Kind::Real(10.0)),
            ("focusStyle", Kind::Whole(0)),
            ("userInteractionEnabledWhileDragging", Flag(false)),
            ("editing", Flag(false)),
        ],
        of_object: &[
            ("editingStyle", Whole(0)),
            ("showingDeleteConfirmation", Nothing),
            ("willTransitionToState:", Nothing),
            ("didTransitionToState:", Nothing),
            ("dragStateDidChange:", Nothing),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(NEW);
    extend(CONTROLS);
    extend(LISTS);
    methods(
        runtime::class_named("UIScrollView"),
        &[
            ("adjustedContentInset", adjusted_insets as usize),
            ("verticalScrollIndicatorInsets", vertical_insets as usize),
            ("setVerticalScrollIndicatorInsets:", set_vertical_insets as usize),
            ("horizontalScrollIndicatorInsets", horizontal_insets as usize),
            ("setHorizontalScrollIndicatorInsets:", set_horizontal_insets as usize),
            ("refreshControl", refresh_control as usize),
            ("setRefreshControl:", set_refresh_control as usize),
        ],
    );
    methods(
        runtime::class_named("UITextView"),
        &[
            ("textContainerInset", text_insets as usize),
            ("setTextContainerInset:", set_text_insets as usize),
        ],
    );
    let separators = [
        ("separatorInset", line_insets as usize),
        ("setSeparatorInset:", set_line_insets as usize),
    ];
    let table = runtime::class_named("UITableView");
    methods(table, &separators);
    methods(table, &[("performBatchUpdates:completion:", batch_updates as usize)]);
    let cell = runtime::class_named("UITableViewCell");
    methods(cell, &separators);
}

insets_property!(vertical_insets, set_vertical_insets, "verticalIndicatorInsets");
insets_property!(horizontal_insets, set_horizontal_insets, "horizontalIndicatorInsets");
insets_property!(kept_text_insets, set_text_insets, "textContainerInset");
insets_property!(line_insets, set_line_insets, "separatorInset");

/// Eight points above and below, as Apple's text views start.
extern "C" fn text_insets(this: Id, selector: Sel) -> Insets {
    if crate::apple::shared::properties::property_get(this, "textContainerInset").is_some() {
        return kept_text_insets(this, selector);
    }
    Insets {
        top: 8.0,
        bottom: 8.0,
        ..Insets::default()
    }
}

/// Nothing here lies over a scroll view but what the game says itself.
extern "C" fn adjusted_insets(this: Id, _: Sel) -> Insets {
    let selector = runtime::sel("contentInset");
    let Some(found) = runtime::imp_for(this, selector) else {
        return Insets::default();
    };
    let ask: extern "C" fn(Id, Sel) -> Insets = unsafe { std::mem::transmute(found) };
    ask(this, selector)
}

extern "C" fn refresh_control(this: Id, _: Sel) -> Id {
    get_id(this, "refreshControl")
}

extern "C" fn set_refresh_control(this: Id, _: Sel, control: Id) {
    property_set_object(this, "refreshControl", control);
}

fn call_with_flag(block: usize, flag: bool) {
    if block != 0 {
        let header = block as *const mach::BlockHeader;
        let invoke: extern "C" fn(usize, u8) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, u8::from(flag));
    }
}

extern "C" fn batch_updates(this: Id, _: Sel, updates: usize, completion: usize) {
    runtime::send(this, "beginUpdates", &[]);
    if updates != 0 {
        unsafe { mach::call_block(updates) };
    }
    runtime::send(this, "endUpdates", &[]);
    call_with_flag(completion, true);
}
