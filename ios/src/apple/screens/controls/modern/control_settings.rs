//! Settings later systems gave controls, texts, lists and gestures, kept and answered.
//!
//! What only changes how a control looks on Apple's newest systems is remembered but not drawn.
//!
//! Used by `super::register`. Uses `shared::{described, object}`, `screens::controls::helpers` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the tables, `register`, insets, batch updates of a list, and cell contents.

use crate::apple::screens::controls::helpers::{get_id, insets_property, Insets};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Itself, Nothing, Part, Whole};
use crate::apple::shared::described::Kind::{self, Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

const NEW: &[Described] = &[
    Described {
        name: "NSTextContainer",
        properties: &[
            ("lineFragmentPadding", Kind::Real(5.0)),
            ("maximumNumberOfLines", Kind::Whole(0)),
            ("lineBreakMode", Kind::Whole(0)),
            ("size", Kind::Pair("height")),
            ("exclusionPaths", Copied),
            ("widthTracksTextView", Flag(true)),
            ("heightTracksTextView", Flag(false)),
            ("layoutManager", Weak),
        ],
        ..BARE
    },
    Described {
        name: "UIListContentTextProperties",
        properties: &[
            ("font", Strong),
            ("color", Strong),
            ("alignment", Kind::Whole(0)),
            ("lineBreakMode", Kind::Whole(4)),
            ("numberOfLines", Kind::Whole(0)),
            ("adjustsFontSizeToFitWidth", Flag(false)),
            ("adjustsFontForContentSizeCategory", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "UIListContentImageProperties",
        properties: &[
            ("tintColor", Strong),
            ("cornerRadius", Kind::Real(0.0)),
            ("maximumSize", Kind::Pair("maximumHeight")),
            ("reservedLayoutSize", Kind::Pair("reservedHeight")),
            ("preferredSymbolConfiguration", Strong),
        ],
        ..BARE
    },
    Described {
        name: "UIListContentConfiguration",
        properties: &[
            ("text", Copied),
            ("attributedText", Copied),
            ("secondaryText", Copied),
            ("secondaryAttributedText", Copied),
            ("image", Strong),
            ("imageToTextPadding", Kind::Real(0.0)),
            ("textToSecondaryTextVerticalPadding", Kind::Real(0.0)),
        ],
        of_object: &[
            ("textProperties", Part("UIListContentTextProperties")),
            ("secondaryTextProperties", Part("UIListContentTextProperties")),
            ("imageProperties", Part("UIListContentImageProperties")),
            ("updatedConfigurationForState:", Itself),
        ],
        ..BARE
    },
];

const CONTROLS: &[Described] = &[
    Described {
        name: "UIControl",
        properties: &[("toolTip", Copied), ("contextMenuInteractionEnabled", Flag(false))],
        of_object: &[
            ("contextMenuInteraction", Nothing),
            ("isSymbolAnimationEnabled", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIButton",
        properties: &[
            ("menu", Copied),
            ("role", Kind::Whole(0)),
            ("changesSelectionAsPrimaryAction", Flag(false)),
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
            ("textContainer", Part("NSTextContainer")),
            ("layoutManager", Nothing),
            ("textStorage", Nothing),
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
        of_object: &[
            ("hasUncommittedUpdates", Nothing),
            ("hasActiveDrag", Nothing),
            ("hasActiveDrop", Nothing),
        ],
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
            ("automaticallyUpdatesContentConfiguration", Flag(true)),
            ("automaticallyUpdatesBackgroundConfiguration", Flag(true)),
            ("backgroundConfiguration", Copied),
            ("configurationUpdateHandler", Copied),
        ],
        of_object: &[
            ("editingStyle", Whole(0)),
            ("showingDeleteConfirmation", Nothing),
            ("willTransitionToState:", Nothing),
            ("didTransitionToState:", Nothing),
            ("setNeedsUpdateConfiguration", Nothing),
            ("updateConfigurationUsingState:", Nothing),
            ("dragStateDidChange:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UICollectionView",
        properties: &[
            ("prefetchDataSource", Weak),
            ("prefetchingEnabled", Flag(true)),
            ("dragDelegate", Weak),
            ("dropDelegate", Weak),
            ("dragInteractionEnabled", Flag(false)),
            ("editing", Flag(false)),
            ("remembersLastFocusedIndexPath", Flag(false)),
            ("selectionFollowsFocus", Flag(false)),
            ("allowsSelectionDuringEditing", Flag(false)),
            ("allowsMultipleSelectionDuringEditing", Flag(false)),
            ("reorderingCadence", Kind::Whole(0)),
            ("selfSizingInvalidation", Kind::Whole(1)),
        ],
        of_object: &[
            ("contextMenuInteraction", Nothing),
            ("beginInteractiveMovementForItemAtIndexPath:", Nothing),
            ("updateInteractiveMovementTargetPosition:", Nothing),
            ("endInteractiveMovement", Nothing),
            ("cancelInteractiveMovement", Nothing),
            ("hasUncommittedUpdates", Nothing),
            ("supplementaryViewForElementKind:atIndexPath:", Nothing),
            ("visibleSupplementaryViewsOfKind:", EmptyList),
            ("indexPathsForVisibleSupplementaryElementsOfKind:", EmptyList),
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
    methods(
        cell,
        &[
            ("defaultContentConfiguration", default_content as usize),
            ("contentConfiguration", content as usize),
            ("setContentConfiguration:", set_content as usize),
        ],
    );
    methods(
        runtime::class_named("UICollectionView"),
        &[("setCollectionViewLayout:animated:completion:", set_layout as usize)],
    );
    methods(
        runtime::class_named("UIPickerView"),
        &[("viewForRow:forComponent:", picker_row as usize)],
    );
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

extern "C" fn set_layout(this: Id, _: Sel, layout: Id, animated: u8, completion: usize) {
    runtime::send(
        this,
        "setCollectionViewLayout:animated:",
        &[layout, usize::from(animated)],
    );
    call_with_flag(completion, true);
}

/// The view the picker's delegate would give for a row.
extern "C" fn picker_row(this: Id, _: Sel, row: isize, component: isize) -> Id {
    let delegate = runtime::send(this, "delegate", &[]);
    let message = "pickerView:viewForRow:forComponent:reusingView:";
    if delegate == 0 || !runtime::responds(delegate, message) {
        return 0;
    }
    runtime::send(delegate, message, &[this, row as usize, component as usize, 0])
}

// ----- What a cell shows -----

extern "C" fn default_content(_this: Id, _: Sel) -> Id {
    let made = runtime::send(runtime::class_named("UIListContentConfiguration"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "init", &[]))
}

extern "C" fn content(this: Id, _: Sel) -> Id {
    get_id(this, "contentConfiguration")
}

/// A list's usual content is shown by the cell's own labels and picture.
extern "C" fn set_content(this: Id, _: Sel, content: Id) {
    let copy = match content {
        0 => 0,
        content => runtime::send(content, "copy", &[]),
    };
    property_set_object(this, "contentConfiguration", copy);
    counted::release(copy);
    if copy == 0 || !runtime::is_kind_of(copy, runtime::class_named("UIListContentConfiguration")) {
        return;
    }
    let label = runtime::send(this, "textLabel", &[]);
    show_text(label, copy, "text", "attributedText", "textProperties");
    let detail = runtime::send(this, "detailTextLabel", &[]);
    show_text(
        detail,
        copy,
        "secondaryText",
        "secondaryAttributedText",
        "secondaryTextProperties",
    );
    let image = runtime::send(copy, "image", &[]);
    let place = runtime::send(this, "imageView", &[]);
    if place != 0 {
        runtime::send(place, "setImage:", &[image]);
    }
    runtime::send(this, "setNeedsLayout", &[]);
}

fn show_text(label: Id, content: Id, plain: &str, styled: &str, look: &str) {
    if label == 0 {
        return;
    }
    let look = runtime::send(content, look, &[]);
    for (part, setter) in [("font", "setFont:"), ("color", "setTextColor:")] {
        let value = runtime::send(look, part, &[]);
        if value != 0 {
            runtime::send(label, setter, &[value]);
        }
    }
    let styled = runtime::send(content, styled, &[]);
    if styled != 0 {
        runtime::send(label, "setAttributedText:", &[styled]);
    } else {
        runtime::send(label, "setText:", &[runtime::send(content, plain, &[])]);
    }
}
