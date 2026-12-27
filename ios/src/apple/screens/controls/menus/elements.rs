//! What a menu holds, read from `UIMenu` and its elements, and choosing one of them.
//!
//! Used by `super::{panel, showing, edit_menu}`. Uses `shared::{answer_blocks, properties}`, `core_data::collections`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, which elements are the same, `Entry` and `Section`, `sections_of`, elements
//! that arrive later, and `run`.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_id, text_of};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{self, BlockHeader};

// `UIMenuElementAttributes`
const DISABLED: usize = 1;
const DESTRUCTIVE: usize = 1 << 1;
const HIDDEN: usize = 1 << 2;
const KEEPS_MENU: usize = 1 << 3;
// `UIMenuOptions`
const SHOWN_INSIDE: usize = 1;
const DESTRUCTIVE_MENU: usize = 1 << 1;
const SINGLE_CHOICE: usize = 1 << 5;
const AS_PALETTE: usize = 1 << 7;
/// `UIMenuElementStateOn`
const ON: usize = 1;
/// What a deferred element's provider answered, and whether it has been asked.
const ANSWER: &str = "deferredAnswer";
const ASKED: &str = "deferredAsked";
const UNCACHED: &str = "uncached";

extern "C" fn perform_command(this: Id, _: Sel, _sender: Id, target: Id) {
    let action = runtime::send(this, "action", &[]);
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    runtime::send(application, "sendAction:to:from:forEvent:", &[action, target, this, 0]);
}

pub(super) fn register() {
    let command = runtime::class_named("UICommand");
    methods(command, &[("performWithSender:target:", perform_command as usize)]);
    let class = runtime::class_named("UIDeferredMenuElement");
    class_methods(class, &[("elementWithUncachedProvider:", uncached as usize)]);
    for name in ["UIAction", "UIMenu", "UICommand"] {
        let same: [(&str, usize); 2] = [("isEqual:", is_equal as usize), ("hash", hash as usize)];
        methods(runtime::class_named(name), &same);
    }
    let menu = runtime::class_named("UIMenu");
    let own: [(&str, usize); 2] = [
        ("copyWithZone:", copy_menu as usize),
        ("identifier", menu_name as usize),
    ];
    methods(menu, &own);
}

// ----- Which elements are the same -----

/// What tells an element apart: its identifier, or a command's message and property list.
fn mark_of(element: Id) -> Id {
    let name = if is(element, "UICommand") {
        "propertyList"
    } else {
        "identifier"
    };
    runtime::send(element, name, &[])
}

fn message_of(element: Id) -> usize {
    if is(element, "UICommand") {
        runtime::send(element, "action", &[])
    } else {
        0
    }
}

/// A menu nobody named gets a name of its own once somebody asks.
extern "C" fn menu_name(this: Id, _: Sel) -> Id {
    if get_id(this, "identifier") == 0 {
        let unique = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
        let unique = text_of(runtime::send(unique, "UUIDString", &[]));
        let name = string::make(&format!("com.apple.menu.dynamic.{unique}"));
        property_set_object(this, "identifier", name);
        counted::release(name);
    }
    get_id(this, "identifier")
}

/// Titles, pictures and children make no difference, so a menu can be found again after it was replaced.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    let alike = ["UIAction", "UIMenu", "UICommand"]
        .iter()
        .any(|class| is(this, class) && is(other, class));
    if !alike || message_of(this) != message_of(other) {
        return false;
    }
    let (mine, theirs) = (mark_of(this), mark_of(other));
    match (mine, theirs) {
        (0, 0) => is(this, "UICommand"),
        (0, _) | (_, 0) => false,
        _ => runtime::send(mine, "isEqual:", &[theirs]) & 0xFF != 0,
    }
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match mark_of(this) {
        0 if is(this, "UICommand") => message_of(this),
        0 => this >> 4,
        mark => runtime::send(mark, "hash", &[]) ^ message_of(this),
    }
}

/// A copied menu has copies of its elements, so turning one of them on leaves the first menu as it was.
extern "C" fn copy_menu(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::lock().class_of(this);
    let made = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    menu_name(this, 0);
    for name in ["title", "subtitle", "image", "identifier"] {
        property_set_object(made, name, property_get(this, name).unwrap_or(0) as Id);
    }
    for name in ["options", "preferredElementSize"] {
        if let Some(value) = property_get(this, name) {
            property_set(made, name, value);
        }
    }
    let copies: Vec<Id> = collections::array_items(runtime::send(this, "children", &[]))
        .into_iter()
        .map(|child| counted::autorelease(runtime::send(child, "copy", &[])))
        .collect();
    let list = collections::array_from(&copies);
    property_set_object(made, "children", list);
    counted::release(list);
    made
}

/// An element that asks its provider each time the menu opens.
extern "C" fn uncached(class: Class, _: Sel, provider: Id) -> Id {
    let made = runtime::send(class, "elementWithProvider:", &[provider]);
    property_set(made, UNCACHED, 1);
    made
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Action,
    Submenu,
    /// Its real elements have been asked for and are not there yet.
    Waiting,
}

/// One row of a menu.
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub(super) element: Id,
    pub(super) kind: Kind,
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) image: Id,
    /// `UIMenuElementState`: off, on or mixed.
    pub(super) state: usize,
    pub(super) disabled: bool,
    pub(super) destructive: bool,
    pub(super) keeps_menu: bool,
    /// The menu whose elements only one of which may be on.
    pub(super) choice_of: Id,
}

/// Rows between two thick lines.
#[derive(Clone, Debug, Default)]
pub(super) struct Section {
    pub(super) title: String,
    /// How many elements stand next to each other in a row: `UIMenuElementSize` small 4, medium 3.
    pub(super) in_row: usize,
    /// Only pictures, as in a row of colors to choose from.
    pub(super) is_palette: bool,
    pub(super) entries: Vec<Entry>,
}

fn whole(object: Id, name: &str) -> usize {
    if runtime::responds(object, name) {
        runtime::send(object, name, &[])
    } else {
        0
    }
}

fn is(object: Id, class: &str) -> bool {
    runtime::is_kind_of(object, runtime::class_named(class))
}

/// The parts of a menu from top to bottom; `arrived` is called when a waiting element has its answer.
pub(super) fn sections_of(menu: Id, arrived: &dyn Fn() -> Box<dyn FnOnce() + Send>) -> Vec<Section> {
    let mut sections = Vec::new();
    let mut open = empty_section(menu);
    // The menu's own title heads the whole panel.
    open.title = String::new();
    collect(menu, menu, arrived, &mut sections, &mut open);
    sections.push(open);
    sections.retain(|section| !section.entries.is_empty());
    sections
}

fn empty_section(menu: Id) -> Section {
    let options = whole(menu, "options");
    let is_palette = options & AS_PALETTE != 0;
    let in_row = match whole(menu, "preferredElementSize") as isize {
        0 => 4,
        1 => 3,
        _ => 1,
    };
    Section {
        title: text_of(runtime::send(menu, "title", &[])),
        in_row: if is_palette { usize::MAX } else { in_row },
        is_palette,
        entries: Vec::new(),
    }
}

fn collect(
    menu: Id,
    parent: Id,
    arrived: &dyn Fn() -> Box<dyn FnOnce() + Send>,
    sections: &mut Vec<Section>,
    open: &mut Section,
) {
    let choice_of = if whole(parent, "options") & SINGLE_CHOICE != 0 {
        parent
    } else {
        0
    };
    for element in collections::array_items(runtime::send(menu, "children", &[])) {
        if is(element, "UIDeferredMenuElement") {
            match answer_of(element, arrived) {
                0 => open.entries.push(waiting(element)),
                answer => collect(answer, parent, arrived, sections, open),
            }
            continue;
        }
        if is(element, "UIMenu") && whole(element, "options") & (SHOWN_INSIDE | AS_PALETTE) != 0 {
            sections.push(std::mem::take(open));
            let mut inside = empty_section(element);
            collect(element, element, arrived, sections, &mut inside);
            sections.push(inside);
            (open.in_row, open.is_palette) = (sections[0].in_row.max(1), false);
            continue;
        }
        open.entries.extend(entry_of(element, choice_of));
    }
}

fn waiting(element: Id) -> Entry {
    Entry {
        element,
        kind: Kind::Waiting,
        title: "Loading…".into(),
        subtitle: String::new(),
        image: 0,
        state: 0,
        disabled: true,
        destructive: false,
        keeps_menu: true,
        choice_of: 0,
    }
}

fn entry_of(element: Id, choice_of: Id) -> Option<Entry> {
    let is_menu = is(element, "UIMenu");
    let attributes = if is_menu { 0 } else { whole(element, "attributes") };
    let told = |name: &str| match runtime::responds(element, name) {
        true => text_of(runtime::send(element, name, &[])),
        false => String::new(),
    };
    let image = picture_of(element);
    let destructive = match is_menu {
        true => whole(element, "options") & DESTRUCTIVE_MENU != 0,
        false => attributes & DESTRUCTIVE != 0,
    };
    let is_empty = is_menu && collections::array_items(runtime::send(element, "children", &[])).is_empty();
    (attributes & HIDDEN == 0).then(|| Entry {
        element,
        kind: if is_menu { Kind::Submenu } else { Kind::Action },
        title: told("title"),
        subtitle: told("subtitle"),
        image,
        state: if is_menu { 0 } else { whole(element, "state") },
        disabled: attributes & DISABLED != 0 || is_empty,
        destructive,
        keeps_menu: attributes & KEEPS_MENU != 0,
        choice_of,
    })
}

/// `UIMenuElementImageVisibilityHidden`
const PICTURE_HIDDEN: usize = 2;

/// The picture an element shows: the one for being on while it is, and none if the program hides it.
fn picture_of(element: Id) -> Id {
    if whole(element, "preferredImageVisibility") == PICTURE_HIDDEN || !runtime::responds(element, "image") {
        return 0;
    }
    if runtime::responds(element, "selectedImage") && whole(element, "state") == ON {
        match runtime::send(element, "selectedImage", &[]) {
            0 => {}
            selected => return selected,
        }
    }
    runtime::send(element, "image", &[])
}

// ----- Elements that arrive later -----

/// A menu with what a deferred element's provider answered, or 0 while that takes.
fn answer_of(element: Id, arrived: &dyn Fn() -> Box<dyn FnOnce() + Send>) -> Id {
    let known = get_id(element, ANSWER);
    let provider = get_id(element, "elementProvider") as usize;
    if known != 0 || property_get(element, ASKED) == Some(1) || provider == 0 {
        return known;
    }
    property_set(element, ASKED, 1);
    counted::retain(element);
    let show_again = arrived();
    let done = answer_block(Box::new(move |[elements, ..]| {
        let menu = runtime::send(
            runtime::class_named("UIMenu"),
            "menuWithTitle:children:",
            &[string::hand_out(""), elements],
        );
        property_set_object(element, ANSWER, menu);
        show_again();
        counted::release(element);
    }));
    let header = provider as *const BlockHeader;
    let invoke: extern "C" fn(usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(provider, done);
    mach::block_release(done as *mut _);
    get_id(element, ANSWER)
}

/// Forgets the answers of elements that want to be asked each time their menu opens.
pub(super) fn closed(menu: Id) {
    for element in collections::array_items(runtime::send(menu, "children", &[])) {
        if is(element, "UIMenu") {
            closed(element);
        } else if is(element, "UIDeferredMenuElement") && property_get(element, UNCACHED) == Some(1) {
            property_set_object(element, ANSWER, 0);
            property_set(element, ASKED, 0);
        }
    }
}

// ----- Choosing -----

/// Does what a chosen element is for, on behalf of `sender`.
pub(super) fn run(entry: &Entry, sender: Id) {
    if entry.choice_of != 0 {
        choose_only(entry.choice_of, entry.element);
    }
    if is(entry.element, "UICommand") {
        let action = runtime::send(entry.element, "action", &[]) as Sel;
        let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
        // The command goes along the chain from what the menu belongs to; its sender is the command.
        let target = match runtime::responds(sender, "targetForAction:withSender:") {
            true => runtime::send(sender, "targetForAction:withSender:", &[action, entry.element]),
            false => 0,
        };
        runtime::send(
            application,
            "sendAction:to:from:forEvent:",
            &[action, target, entry.element, 0],
        );
    } else if runtime::responds(entry.element, "performWithSender:target:") {
        runtime::send(entry.element, "performWithSender:target:", &[sender, 0]);
    }
}

/// Turns on one element of a menu with a single choice and the others off.
pub(super) fn choose_only(menu: Id, chosen: Id) {
    for element in collections::array_items(runtime::send(menu, "children", &[])) {
        if is(element, "UIMenu") {
            choose_only(element, chosen);
        } else if runtime::responds(element, "setState:") {
            runtime::send(element, "setState:", &[if element == chosen { ON } else { 0 }]);
        }
    }
}

/// The first element of a menu and its submenus that is on, or else the first one; 0 in an empty menu.
pub(super) fn chosen_in(menu: Id) -> Id {
    let mut leaves = Vec::new();
    add_leaves(menu, &mut leaves);
    let on = leaves.iter().copied().find(|&leaf| whole(leaf, "state") == ON);
    on.or(leaves.first().copied()).unwrap_or(0)
}

fn add_leaves(menu: Id, leaves: &mut Vec<Id>) {
    for element in collections::array_items(runtime::send(menu, "children", &[])) {
        if is(element, "UIMenu") {
            add_leaves(element, leaves);
        } else if runtime::responds(element, "setState:") {
            leaves.push(element);
        }
    }
}
