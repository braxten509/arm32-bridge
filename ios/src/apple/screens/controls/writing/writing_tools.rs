//! `UIWritingToolsCoordinator` and the text views' Writing Tools settings.
//!
//! There is no language model here, so Writing Tools are never available: the coordinator says so, and stays
//! inactive, as on an iPhone without Apple Intelligence.
//!
//! Used by `super::register`. Uses `shared::described` and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, and what the coordinator answers.

use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods, register_protocol};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIWritingToolsBehaviorNone`
const BEHAVIOR_NONE: isize = -1;

const CLASSES: &[Described] = &[
    Described {
        name: "UIWritingToolsCoordinator",
        properties: &[
            ("delegate", Weak),
            ("preferredBehavior", Whole(0)),
            ("preferredResultOptions", Whole(0)),
            ("effectContainerView", Weak),
            ("decorationContainerView", Weak),
            ("includesTextListMarkers", Flag(true)),
            ("view", Weak),
        ],
        ..BARE
    },
    Described {
        name: "UIWritingToolsCoordinatorContext",
        properties: &[("attributedString", Copied), ("identifier", Strong)],
        ..BARE
    },
    Described {
        name: "UIWritingToolsCoordinatorAnimationParameters",
        properties: &[
            ("duration", Real(0.0)),
            ("delay", Real(0.0)),
            ("progressHandler", Copied),
            ("completionHandler", Copied),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    register_protocol(
        "UIWritingToolsCoordinatorDelegate",
        &[
            (
                "writingToolsCoordinator:requestsContextsForScope:completion:",
                "v@:@q@?",
            ),
            (
                "writingToolsCoordinator:replaceRange:inContext:proposedText:reason:animationParameters:completion:",
                "v@:@{_NSRange=QQ}@@q@@?",
            ),
            ("writingToolsCoordinator:selectRanges:inContext:completion:", "v@:@@@?"),
            (
                "writingToolsCoordinator:requestsBoundingBezierPathsForRange:inContext:completion:",
                "v@:@{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:requestsUnderlinePathsForRange:inContext:completion:",
                "v@:@{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:prepareForTextAnimation:forRange:inContext:completion:",
                "v@:@q{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:requestsPreviewForTextAnimation:ofRange:inContext:completion:",
                "v@:@q{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:requestsPreviewForTextAnimation:ofRange:inContext:textDecoration:completion:",
                "v@:@q{_NSRange=QQ}@@@?",
            ),
            (
                "writingToolsCoordinator:finishTextAnimation:forRange:inContext:completion:",
                "v@:@q{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:requestsSingleContainerSubrangesOfRange:inContext:completion:",
                "v@:@{_NSRange=QQ}@@?",
            ),
            (
                "writingToolsCoordinator:requestsDecorationContainerViewForRange:inContext:completion:",
                "v@:@{_NSRange=QQ}@@?",
            ),
            ("writingToolsCoordinator:willChangeToState:completion:", "v@:@q@?"),
            (
                "writingToolsCoordinator:requestsRangeInContextWithIdentifierForPoint:completion:",
                "v@:@{CGPoint=dd}@?",
            ),
            (
                "writingToolsCoordinator:requestsGrammarResultsForContext:completion:",
                "v@:@@@?",
            ),
            ("writingToolsCoordinator:setGrammarCheckingEnabled:", "v@:@B"),
        ],
    );
    describe(CLASSES);
    let coordinator = runtime::class_named("UIWritingToolsCoordinator");
    class_methods(coordinator, &[("isWritingToolsAvailable", no as usize)]);
    let nothing = crate::apple::shared::stubs::return_nothing as usize;
    methods(
        coordinator,
        &[
            ("initWithDelegate:", init as usize),
            ("behavior", behavior as usize),
            ("resultOptions", zero as usize),
            ("state", zero as usize),
            // Nothing is under way that edits, reflows or animations could touch.
            ("updateRange:withText:reason:forContextWithIdentifier:", nothing),
            ("updateForReflowedTextInContextWithIdentifier:", nothing),
            ("startTextAnimation:forRange:inContext:writingDirection:", zero as usize),
            ("showGrammarPresentationForRange:inContext:", no as usize),
            ("cancelTextAnimationsWithIdentifiers:", nothing),
            ("stopWritingTools", nothing),
            ("willMoveToView:", nothing),
            ("didMoveToView:", moved as usize),
        ],
    );
    methods(
        runtime::class_named("UIWritingToolsCoordinatorContext"),
        &[
            ("initWithAttributedString:range:", init_context as usize),
            ("range", range as usize),
            ("resolvedRange", range as usize),
        ],
    );
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("writingToolsBehavior", text_behavior as usize),
                ("setWritingToolsBehavior:", set_text_behavior as usize),
                ("allowedWritingToolsResultOptions", result_options as usize),
                ("setAllowedWritingToolsResultOptions:", set_result_options as usize),
                ("isWritingToolsActive", no as usize),
            ],
        );
    }
}

extern "C" fn no(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn zero(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn behavior(_: Id, _: Sel) -> isize {
    BEHAVIOR_NONE
}

extern "C" fn init(this: Id, _: Sel, delegate: Id) -> Id {
    property_set(this, "delegate", delegate as u64);
    this
}

extern "C" fn moved(this: Id, _: Sel, view: Id) {
    property_set(this, "view", view as u64);
}

extern "C" fn init_context(this: Id, _: Sel, text: Id, location: usize, length: usize) -> Id {
    let copy = match text {
        0 => 0,
        text => runtime::send(text, "copy", &[]),
    };
    property_set_object(this, "attributedString", copy);
    counted::release(copy);
    property_set(this, "range", location as u64);
    property_set(this, "range.length", length as u64);
    let identifier = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    property_set_object(this, "identifier", identifier);
    this
}

/// An `NSRange`.
#[repr(C)]
struct Range {
    location: usize,
    length: usize,
}

extern "C" fn range(this: Id, _: Sel) -> Range {
    Range {
        location: property_get(this, "range").unwrap_or(0) as usize,
        length: property_get(this, "range.length").unwrap_or(0) as usize,
    }
}

extern "C" fn text_behavior(this: Id, _: Sel) -> isize {
    property_get(this, "writingToolsBehavior").map_or(0, |behavior| behavior as isize)
}

extern "C" fn set_text_behavior(this: Id, _: Sel, behavior: isize) {
    property_set(this, "writingToolsBehavior", behavior as u64);
}

extern "C" fn result_options(this: Id, _: Sel) -> usize {
    property_get(this, "allowedWritingToolsResultOptions").unwrap_or(0) as usize
}

extern "C" fn set_result_options(this: Id, _: Sel, options: usize) {
    property_set(this, "allowedWritingToolsResultOptions", options as u64);
}
