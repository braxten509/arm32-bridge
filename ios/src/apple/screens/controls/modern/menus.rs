//! Menus, row buttons, spoken elements and pickers of later systems, as tables.
//!
//! Used by `super::register`. Uses `super::super::helpers`, `crate::apple::shared::{described, object}` and
//! `crate::apple_objects::runtime`.
//!
//! They keep what a game gives them. No menu comes up here, and a picker of files, fonts or colors closes at
//! once as if the player had left it.
//!
//! Main parts, in order: `register`, the tables (menus, what a screen reader reads, pickers), and the methods
//! that need more than a table: places of spoken elements and the words of a keyboard's language.

use crate::apple::core_data::collections;
use crate::apple::core_data::string::Range;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Fill, Itself, Leave, Make, Nothing, Shared, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Text, Weak, Whole as Number};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NO: isize = 0;
/// What screens here are asked once they would be up.
const SHOWN: &str = "gamebridgeAnswerShown";

pub(super) fn register() {
    for table in [MENUS, SPOKEN, PICKERS, LANGUAGES] {
        describe(table);
    }
    methods(
        runtime::class_named("UIMenuController"),
        &[
            ("setTargetRect:inView:", ignore_place as usize),
            ("showMenuFromView:rect:", ignore_view_place as usize),
        ],
    );
    methods(
        runtime::class_named("UIAccessibilityElement"),
        &[
            ("accessibilityFrame", spoken_frame as usize),
            ("setAccessibilityFrame:", set_spoken_frame as usize),
            ("accessibilityActivationPoint", spoken_point as usize),
        ],
    );
    class_methods(
        runtime::class_named("UITextInputMode"),
        &[
            ("currentInputMode", language_now as usize),
            ("activeInputModes", languages as usize),
        ],
    );
    class_methods(
        runtime::class_named("UITextChecker"),
        &[("hasLearnedWord:", has_learned as usize)],
    );
    methods(
        runtime::class_named("UITextChecker"),
        &[(
            "rangeOfMisspelledWordInString:range:startingAt:wrap:language:",
            no_mistake as usize,
        )],
    );
}

const MENUS: &[Described] = &[
    Described {
        name: "UIMenuItem",
        properties: &[("title", Copied), ("action", Number(0))],
        of_object: &[("initWithTitle:action:", Fill(&["title", "action"]))],
        ..BARE
    },
    Described {
        name: "UIMenuController",
        properties: &[("menuItems", Copied), ("arrowDirection", Number(0))],
        of_class: &[("sharedMenuController", Shared)],
        of_object: &[
            ("isMenuVisible", Whole(NO)),
            ("setMenuVisible:", Nothing),
            ("setMenuVisible:animated:", Nothing),
            ("hideMenu", Nothing),
            ("hideMenuFromView:", Nothing),
            ("update", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIContextualAction",
        properties: &[
            ("style", Number(0)),
            ("title", Copied),
            ("handler", Copied),
            ("backgroundColor", Strong),
            ("image", Strong),
        ],
        of_class: &[(
            "contextualActionWithStyle:title:handler:",
            Make(&["style", "title", "handler"]),
        )],
        ..BARE
    },
    Described {
        name: "UISwipeActionsConfiguration",
        properties: &[("actions", Copied), ("performsFirstActionWithFullSwipe", Flag(true))],
        of_class: &[("configurationWithActions:", Make(&["actions"]))],
        ..BARE
    },
    Described {
        name: "UITableViewRowAction",
        properties: &[
            ("style", Number(0)),
            ("title", Copied),
            ("handler", Copied),
            ("backgroundColor", Strong),
            ("backgroundEffect", Strong),
        ],
        of_class: &[(
            "rowActionWithStyle:title:handler:",
            Make(&["style", "title", "handler"]),
        )],
        ..BARE
    },
    Described {
        name: "UIContextMenuConfiguration",
        properties: &[
            ("identifier", Strong),
            ("previewProvider", Copied),
            ("actionProvider", Copied),
            ("badgeCount", Number(0)),
            ("preferredMenuElementOrder", Number(0)),
            ("secondaryItemIdentifiers", Copied),
        ],
        of_class: &[(
            "configurationWithIdentifier:previewProvider:actionProvider:",
            Make(&["identifier", "previewProvider", "actionProvider"]),
        )],
        ..BARE
    },
    Described {
        name: "UIContextMenuInteraction",
        properties: &[("delegate", Weak), ("view", Weak), ("menuAppearance", Number(0))],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
            ("dismissMenu", Nothing),
            ("updateVisibleMenuWithBlock:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIEditMenuInteraction",
        properties: &[("delegate", Weak), ("view", Weak)],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
            ("presentEditMenuWithConfiguration:", Nothing),
            ("dismissMenu", Nothing),
            ("reloadVisibleMenu", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIPreviewAction",
        properties: &[("title", Copied), ("style", Number(0)), ("handler", Copied)],
        of_class: &[("actionWithTitle:style:handler:", Make(&["title", "style", "handler"]))],
        ..BARE
    },
    Described {
        name: "UIPreviewInteraction",
        properties: &[("delegate", Weak), ("view", Weak)],
        of_object: &[("initWithView:", Fill(&["view"])), ("cancelInteraction", Nothing)],
        ..BARE
    },
    Described {
        name: "UIDragInteraction",
        properties: &[
            ("delegate", Weak),
            ("view", Weak),
            ("enabled", Flag(false)),
            ("allowsSimultaneousRecognitionDuringLift", Flag(false)),
        ],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIDropInteraction",
        properties: &[
            ("delegate", Weak),
            ("view", Weak),
            ("allowsSimultaneousDropSessions", Flag(false)),
        ],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIPencilInteraction",
        properties: &[("delegate", Weak), ("view", Weak), ("enabled", Flag(true))],
        of_class: &[
            ("preferredTapAction", Whole(NO)),
            ("preferredSqueezeAction", Whole(NO)),
            ("prefersPencilOnlyDrawing", Whole(NO)),
        ],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIKey",
        properties: &[
            ("characters", Text("")),
            ("charactersIgnoringModifiers", Text("")),
            ("modifierFlags", Number(0)),
            ("keyCode", Number(0)),
        ],
        ..BARE
    },
];

/// What a screen reader would read; none runs here.
const SPOKEN: &[Described] = &[
    Described {
        name: "UIAccessibilityElement",
        properties: &[
            ("accessibilityContainer", Weak),
            ("isAccessibilityElement", Number(1)),
            ("accessibilityLabel", Copied),
            ("accessibilityHint", Copied),
            ("accessibilityValue", Copied),
            ("accessibilityIdentifier", Copied),
            ("accessibilityLanguage", Copied),
            ("accessibilityTraits", Number(0)),
            ("accessibilityCustomActions", Copied),
            ("accessibilityElements", Copied),
        ],
        of_object: &[("initWithAccessibilityContainer:", Fill(&["accessibilityContainer"]))],
        ..BARE
    },
    Described {
        name: "UIAccessibilityCustomAction",
        properties: &[
            ("name", Copied),
            ("target", Weak),
            ("selector", Number(0)),
            ("image", Strong),
            ("actionHandler", Copied),
            ("category", Copied),
        ],
        of_object: &[
            ("initWithName:target:selector:", Fill(&["name", "target", "selector"])),
            (
                "initWithName:image:target:selector:",
                Fill(&["name", "image", "target", "selector"]),
            ),
            ("initWithName:actionHandler:", Fill(&["name", "actionHandler"])),
            (
                "initWithName:image:actionHandler:",
                Fill(&["name", "image", "actionHandler"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UILargeContentViewerInteraction",
        properties: &[("delegate", Weak), ("view", Weak)],
        of_object: &[
            ("initWithDelegate:", Fill(&["delegate"])),
            ("willMoveToView:", Nothing),
            ("didMoveToView:", Nothing),
            ("gestureRecognizerForExclusionRelationship", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIFocusGuide",
        parent: "UILayoutGuide",
        properties: &[
            ("enabled", Flag(true)),
            ("preferredFocusEnvironments", Copied),
            ("preferredFocusedView", Weak),
        ],
        ..BARE
    },
    Described {
        name: "UIHoverGestureRecognizer",
        parent: "UIGestureRecognizer",
        properties: &[("zOffset", Real(0.0)), ("altitudeAngle", Real(0.0))],
        ..BARE
    },
];

const PICKERS: &[Described] = &[
    Described {
        name: "UIDocumentPickerViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("allowsMultipleSelection", Flag(false)),
            ("shouldShowFileExtensions", Flag(false)),
            ("directoryURL", Copied),
            ("documentPickerMode", Number(0)),
        ],
        of_object: &[
            ("initWithDocumentTypes:inMode:", Fill(&["", "documentPickerMode"])),
            ("initForOpeningContentTypes:", Itself),
            ("initForOpeningContentTypes:asCopy:", Itself),
            ("initWithURL:inMode:", Fill(&["", "documentPickerMode"])),
            ("initWithURLs:inMode:", Fill(&["", "documentPickerMode"])),
            ("initForExportingURLs:", Itself),
            ("initForExportingURLs:asCopy:", Itself),
            (SHOWN, Leave("delegate", &[], &["documentPickerWasCancelled:"])),
        ],
        ..BARE
    },
    Described {
        name: "UIDocumentMenuViewController",
        parent: "UIViewController",
        properties: &[("delegate", Weak)],
        of_object: &[
            ("initWithDocumentTypes:inMode:", Itself),
            ("initWithURL:inMode:", Itself),
            ("addOptionWithTitle:image:order:handler:", Nothing),
            (SHOWN, Leave("delegate", &[], &["documentMenuWasCancelled:"])),
        ],
        ..BARE
    },
    Described {
        name: "UIDocumentBrowserViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("allowsDocumentCreation", Flag(true)),
            ("allowsPickingMultipleItems", Flag(false)),
            ("additionalLeadingNavigationBarButtonItems", Copied),
            ("additionalTrailingNavigationBarButtonItems", Copied),
            ("customActions", Copied),
            ("browserUserInterfaceStyle", Number(0)),
        ],
        of_object: &[
            ("initForOpeningFilesWithContentTypes:", Itself),
            ("initForOpeningContentTypes:", Itself),
        ],
        ..BARE
    },
    Described {
        name: "UIDocumentInteractionController",
        properties: &[
            ("URL", Strong),
            ("UTI", Copied),
            ("name", Copied),
            ("annotation", Strong),
            ("delegate", Weak),
        ],
        of_class: &[("interactionControllerWithURL:", Make(&["URL"]))],
        of_object: &[
            ("icons", EmptyList),
            ("gestureRecognizers", EmptyList),
            ("presentPreviewAnimated:", Whole(NO)),
            ("presentOptionsMenuFromBarButtonItem:animated:", Whole(NO)),
            ("presentOpenInMenuFromBarButtonItem:animated:", Whole(NO)),
            ("presentOptionsMenuFromRect:inView:animated:", Whole(NO)),
            ("presentOpenInMenuFromRect:inView:animated:", Whole(NO)),
            ("dismissPreviewAnimated:", Nothing),
            ("dismissMenuAnimated:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIColorPickerViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("selectedColor", Strong),
            ("supportsAlpha", Flag(true)),
        ],
        of_object: &[(SHOWN, Leave("delegate", &[], &["colorPickerViewControllerDidFinish:"]))],
        ..BARE
    },
    Described {
        name: "UIColorWell",
        parent: "UIControl",
        properties: &[
            ("title", Copied),
            ("selectedColor", Strong),
            ("supportsAlpha", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "UIFontPickerViewControllerConfiguration",
        properties: &[
            ("includeFaces", Flag(false)),
            ("displayUsingSystemFont", Flag(false)),
            ("filteredTraits", Number(0)),
            ("filteredLanguagesPredicate", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIFontPickerViewController",
        parent: "UIViewController",
        properties: &[
            ("configuration", Copied),
            ("delegate", Weak),
            ("selectedFontDescriptor", Strong),
        ],
        of_object: &[
            ("initWithConfiguration:", Fill(&["configuration"])),
            (SHOWN, Leave("delegate", &[], &["fontPickerViewControllerDidCancel:"])),
        ],
        ..BARE
    },
    Described {
        name: "UIReferenceLibraryViewController",
        parent: "UIViewController",
        of_class: &[("dictionaryHasDefinitionForTerm:", Whole(NO))],
        of_object: &[("initWithTerm:", Itself)],
        ..BARE
    },
    Described {
        name: "QLPreviewController",
        parent: "UIViewController",
        properties: &[
            ("dataSource", Weak),
            ("delegate", Weak),
            ("currentPreviewItemIndex", Number(0)),
        ],
        of_class: &[("canPreviewItem:", Whole(NO))],
        of_object: &[
            ("reloadData", Nothing),
            ("refreshCurrentPreviewItem", Nothing),
            ("currentPreviewItem", Nothing),
            (
                SHOWN,
                Leave(
                    "delegate",
                    &["previewControllerWillDismiss:"],
                    &["previewControllerDidDismiss:"],
                ),
            ),
        ],
    },
];

const LANGUAGES: &[Described] = &[
    Described {
        name: "UITextInputMode",
        properties: &[("primaryLanguage", Text("en-US"))],
        ..BARE
    },
    Described {
        name: "UILexiconEntry",
        properties: &[("documentText", Text("")), ("userInput", Text(""))],
        ..BARE
    },
    Described {
        name: "UILexicon",
        of_object: &[("entries", EmptyList)],
        ..BARE
    },
    Described {
        name: "UITextChecker",
        properties: &[("ignoredWords", Copied)],
        of_class: &[
            ("availableLanguages", EmptyList),
            ("learnWord:", Nothing),
            ("unlearnWord:", Nothing),
        ],
        of_object: &[
            ("guessesForWordRange:inString:language:", EmptyList),
            ("completionsForPartialWordRange:inString:language:", EmptyList),
            ("ignoreWord:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UITextInputPasswordRules",
        properties: &[("passwordRulesDescriptor", Copied)],
        of_class: &[("passwordRulesWithDescriptor:", Make(&["passwordRulesDescriptor"]))],
        ..BARE
    },
    Described {
        name: "UITextInputAssistantItem",
        properties: &[
            ("leadingBarButtonGroups", Copied),
            ("trailingBarButtonGroups", Copied),
            ("allowsHidingShortcuts", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "UIBarButtonItemGroup",
        properties: &[("barButtonItems", Copied), ("representativeItem", Strong)],
        of_object: &[
            (
                "initWithBarButtonItems:representativeItem:",
                Fill(&["barButtonItems", "representativeItem"]),
            ),
            ("isDisplayingRepresentativeItem", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "UIInputView",
        parent: "UIView",
        properties: &[("inputViewStyle", Number(0)), ("allowsSelfSizing", Flag(false))],
        ..BARE
    },
    Described {
        name: "UIPasteConfiguration",
        properties: &[("acceptableTypeIdentifiers", Copied)],
        of_object: &[
            (
                "initWithAcceptableTypeIdentifiers:",
                Fill(&["acceptableTypeIdentifiers"]),
            ),
            ("addAcceptableTypeIdentifiers:", Nothing),
        ],
        ..BARE
    },
];

// ----- more than a table can say -----

extern "C" fn ignore_place(_this: Id, _: Sel, _place: Rect, _view: Id) {}

extern "C" fn ignore_view_place(_this: Id, _: Sel, _view: Id, _place: Rect) {}

const FRAME: [&str; 4] = ["spoken.x", "spoken.y", "spoken.width", "spoken.height"];

fn spoken_place(this: Id) -> Rect {
    let [x, y, width, height] = FRAME.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, width, height)
}

extern "C" fn spoken_frame(this: Id, _: Sel) -> Rect {
    spoken_place(this)
}

extern "C" fn set_spoken_frame(this: Id, _: Sel, place: Rect) {
    let numbers = [place.origin.x, place.origin.y, place.size.width, place.size.height];
    for (key, number) in FRAME.into_iter().zip(numbers) {
        property_set(this, key, number.to_bits());
    }
}

/// The middle of the element's place.
extern "C" fn spoken_point(this: Id, _: Sel) -> Point {
    let place = spoken_place(this);
    Point {
        x: place.origin.x + place.size.width / 2.0,
        y: place.origin.y + place.size.height / 2.0,
    }
}

/// The phone's first language, which its keyboard writes.
extern "C" fn language_now(class: Class, _: Sel) -> Id {
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    let known = runtime::send(runtime::class_named("NSLocale"), "preferredLanguages", &[]);
    if let Some(&first) = collections::array_items(known).first() {
        runtime::send(made, "setPrimaryLanguage:", &[first]);
    }
    counted::autorelease(made)
}

extern "C" fn languages(class: Class, selector: Sel) -> Id {
    collections::array_autoreleased(&[language_now(class, selector)])
}

extern "C" fn has_learned(_class: Class, _: Sel, _word: Id) -> bool {
    false
}

/// `{NSNotFound, 0}`: without a word list every word is right.
extern "C" fn no_mistake(_this: Id, _: Sel, _text: Id, _start: usize, _length: usize) -> Range {
    Range {
        location: isize::MAX as usize,
        length: 0,
    }
}
