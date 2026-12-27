//! The menu bar an iPad shows with a keyboard: what stands in it, and how a program changes it.
//!
//! Used by `super::register`, `super::text_commands` and `controls::presses`, which does the shortcuts in it. Uses
//! `super::edits` for changing a menu's tree, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! A phone shows no bar, so only the shortcuts are seen of it.
//!
//! Main parts, in order: the classes, `register`, the usual menus, building, and the menu systems.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use super::edits;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Strong, Whole};
use crate::apple::shared::described::{describe, shared, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

/// `UIKeyModifierFlags`
const SHIFT: usize = 1 << 17;
const ALTERNATE: usize = 1 << 19;
const COMMAND: usize = 1 << 20;
/// `UIMenuOptionsDisplayInline`
const INSIDE: usize = 1;

const CLASSES: &[Described] = &[
    Described {
        name: "UIMainMenuSystemConfiguration",
        properties: &[
            ("newScenePreference", Whole(0)),
            ("documentPreference", Whole(0)),
            ("printingPreference", Whole(0)),
            ("findingPreference", Whole(0)),
            ("findingConfiguration", Strong),
            ("toolbarPreference", Whole(0)),
            ("sidebarPreference", Whole(0)),
            ("inspectorPreference", Whole(0)),
            ("textFormattingPreference", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "UIMenuDisplayPreferences",
        properties: &[("maximumNumberOfTitleLines", Whole(1))],
        of_class: &[("new", Make(&[]))],
        ..BARE
    },
];

/// The menu bar as last built, held.
static MAIN: Mutex<Id> = Mutex::new(0);
static OUTDATED: AtomicBool = AtomicBool::new(true);

pub(super) fn register() {
    describe(CLASSES);
    let system = define_class("UIMenuSystem", "NSObject", 8);
    class_methods(
        system,
        &[
            ("mainSystem", main_system as usize),
            ("contextSystem", context_system as usize),
        ],
    );
    methods(
        system,
        &[
            ("setNeedsRebuild", needs_rebuild as usize),
            ("setNeedsRevalidate", stubs::return_nothing as usize),
        ],
    );
    let main = define_class("UIMainMenuSystem", "UIMenuSystem", 8);
    class_methods(main, &[("sharedSystem", main_system as usize)]);
    methods(
        main,
        &[("setBuildConfiguration:buildHandler:", set_build_handler as usize)],
    );
    let context = define_class("UIContextMenuSystem", "UIMenuSystem", 8);
    class_methods(context, &[("sharedSystem", context_system as usize)]);
    edits::register();
    methods(
        runtime::class_named("UIResponder"),
        &[
            ("buildMenuWithBuilder:", stubs::return_nothing as usize),
            ("validateCommand:", stubs::return_nothing as usize),
        ],
    );
}

// ----- The usual menus -----

/// A title, the message it sends, and the key with its modifiers ("" for none).
type Usual = (&'static str, &'static str, &'static str, usize);

const UNDOING: [Usual; 2] = [("Undo", "undo:", "z", COMMAND), ("Redo", "redo:", "z", COMMAND | SHIFT)];
const EDITING: [Usual; 6] = [
    ("Cut", "cut:", "x", COMMAND),
    ("Copy", "copy:", "c", COMMAND),
    ("Paste", "paste:", "v", COMMAND),
    (
        "Paste and Match Style",
        "pasteAndMatchStyle:",
        "v",
        COMMAND | SHIFT | ALTERNATE,
    ),
    ("Delete", "delete:", "", 0),
    ("Select All", "selectAll:", "a", COMMAND),
];
const FINDING: [Usual; 5] = [
    ("Find", "find:", "f", COMMAND),
    ("Find and Replace", "findAndReplace:", "f", COMMAND | ALTERNATE),
    ("Find Next", "findNext:", "g", COMMAND),
    ("Find Previous", "findPrevious:", "g", COMMAND | SHIFT),
    ("Use Selection for Find", "useSelectionForFind:", "e", COMMAND),
];
const STYLES: [Usual; 3] = [
    ("Bold", "toggleBoldface:", "b", COMMAND),
    ("Italic", "toggleItalics:", "i", COMMAND),
    ("Underline", "toggleUnderline:", "u", COMMAND),
];
const SIZES: [Usual; 2] = [
    ("Bigger", "increaseSize:", "=", COMMAND),
    ("Smaller", "decreaseSize:", "-", COMMAND),
];
const ALIGNING: [Usual; 4] = [
    ("Align Left", "alignLeft:", "{", COMMAND),
    ("Center", "alignCenter:", "|", COMMAND),
    ("Align Right", "alignRight:", "}", COMMAND),
    ("Justify", "alignJustified:", "", 0),
];
const FILES: [Usual; 2] = [
    ("Print…", "printContent:", "p", COMMAND),
    ("Close", "performClose:", "w", COMMAND),
];

fn command((title, action, input, flags): Usual) -> Id {
    let title = string::hand_out(title);
    let action = runtime::sel(action);
    if input.is_empty() {
        return runtime::send(
            runtime::class_named("UICommand"),
            "commandWithTitle:image:action:propertyList:",
            &[title, 0, action, 0],
        );
    }
    runtime::send(
        runtime::class_named("UIKeyCommand"),
        "commandWithTitle:image:action:input:modifierFlags:propertyList:",
        &[title, 0, action, string::hand_out(input), flags, 0],
    )
}

fn menu(title: &str, identifier: &str, options: usize, children: &[Id]) -> Id {
    runtime::send(
        runtime::class_named("UIMenu"),
        "menuWithTitle:image:identifier:options:children:",
        &[
            string::hand_out(title),
            0,
            string::hand_out(identifier),
            options,
            collections::array_autoreleased(children),
        ],
    )
}

fn group(title: &str, identifier: &str, options: usize, commands: &[Usual]) -> Id {
    let children: Vec<Id> = commands.iter().map(|&usual| command(usual)).collect();
    menu(title, identifier, options, &children)
}

fn usual_menus() -> Id {
    let file = [group("", "com.apple.menu.print", INSIDE, &FILES)];
    let edit = [
        group("", "com.apple.menu.undo-redo", INSIDE, &UNDOING),
        group("", "com.apple.menu.standard-edit", INSIDE, &EDITING),
        group("Find", "com.apple.menu.find", 0, &FINDING),
    ];
    let format = [
        group("Font", "com.apple.menu.text-style", 0, &STYLES),
        group("", "com.apple.menu.text-size", INSIDE, &SIZES),
        group("Alignment", "com.apple.menu.alignment", 0, &ALIGNING),
    ];
    let top = [
        menu("", "com.apple.menu.application", 0, &[]),
        menu("File", "com.apple.menu.file", 0, &file),
        menu("Edit", "com.apple.menu.edit", 0, &edit),
        menu("Format", "com.apple.menu.format", 0, &format),
        menu("View", "com.apple.menu.view", 0, &[]),
        menu("Window", "com.apple.menu.window", 0, &[]),
        menu("Help", "com.apple.menu.help", 0, &[]),
    ];
    menu("", "com.apple.menu.root", 0, &top)
}

// ----- Building -----

/// The block a program gave the main menu system to build its menus with, held.
static BUILD_HANDLER: Mutex<Id> = Mutex::new(0);

fn build() -> Id {
    let builder = edits::builder(main_system(0, 0), usual_menus());
    let handler = *BUILD_HANDLER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if handler != 0 {
        // SAFETY: a `void (^)(id<UIMenuBuilder>)`.
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, builder);
    }
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let delegate = runtime::send(application, "delegate", &[]);
    if delegate != 0 && runtime::responds(delegate, "buildMenuWithBuilder:") {
        runtime::send(delegate, "buildMenuWithBuilder:", &[builder]);
    }
    edits::root(builder)
}

fn main_menu() -> Id {
    let known = *MAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !OUTDATED.swap(false, Ordering::Relaxed) && known != 0 {
        return known;
    }
    let made = counted::retain(build());
    let mut main = MAIN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    counted::release(*main);
    *main = made;
    made
}

fn add_commands(menu: Id, commands: &mut Vec<Id>) {
    let children = runtime::send(menu, "children", &[]);
    if children == 0 {
        return;
    }
    let is_menu = runtime::class_named("UIMenu");
    for element in collections::array_items(children) {
        if runtime::is_kind_of(element, is_menu) {
            add_commands(element, commands);
        } else if runtime::responds(element, "input") {
            commands.push(element);
        }
    }
}

/// The menu bar's commands that have a key.
pub(crate) fn shortcut_commands() -> Vec<Id> {
    let mut commands = Vec::new();
    add_commands(main_menu(), &mut commands);
    commands
}

/// A menu over a view after the responders from it on have changed it.
pub(super) fn context_menu(menu: Id, responder: Id) -> Id {
    let builder = edits::builder(context_system(0, 0), menu);
    let mut current = responder;
    for _ in 0..MOST_RESPONDERS {
        if current == 0 {
            break;
        }
        if runtime::responds(current, "buildMenuWithBuilder:") {
            runtime::send(current, "buildMenuWithBuilder:", &[builder]);
        }
        current = runtime::send(current, "nextResponder", &[]);
    }
    edits::root(builder)
}

const MOST_RESPONDERS: usize = 256;

// ----- The systems -----

extern "C" fn main_system(_: Class, _: Sel) -> Id {
    shared(runtime::class_named("UIMainMenuSystem"))
}

extern "C" fn context_system(_: Class, _: Sel) -> Id {
    shared(runtime::class_named("UIContextMenuSystem"))
}

extern "C" fn needs_rebuild(this: Id, _: Sel) {
    if this == main_system(0, 0) {
        OUTDATED.store(true, Ordering::Relaxed);
    }
}

extern "C" fn set_build_handler(this: Id, _: Sel, configuration: Id, handler: usize) {
    property_set_object(this, "buildConfiguration", configuration);
    let copy = match handler {
        0 => 0,
        handler => mach::block_copy(handler as *mut _) as Id,
    };
    let mut kept = BUILD_HANDLER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *kept != 0 {
        mach::block_release(*kept as *mut _);
    }
    *kept = copy;
    drop(kept);
    OUTDATED.store(true, Ordering::Relaxed);
}
