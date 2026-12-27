//! Pasting item providers: responders' paste configurations, text views' paste delegates, and `UIPasteControl`.
//!
//! Used by `super::register` and `controls::menus`, whose Paste command asks the delegate. Uses
//! `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, configurations, responders, a text view's paste with its delegate, the paste
//! items, and `UIPasteControl`.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{get_flag, get_id, later, new_view_named, set_frame, view_class};
use crate::apple::shared::answer_blocks::answer_block;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIControlEventTouchUpInside`
const TOUCHED: usize = 1 << 6;
const BUTTON: Size = Size {
    width: 78.0,
    height: 34.0,
};

const CLASSES: &[Described] = &[
    Described {
        name: "UITextPasteItem",
        properties: &[
            ("itemProvider", Strong),
            ("localObject", Strong),
            ("defaultAttributes", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIPasteControlConfiguration",
        properties: &[
            ("baseBackgroundColor", Strong),
            ("baseForegroundColor", Strong),
            ("cornerStyle", Whole(0)),
            ("cornerRadius", Real(0.0)),
            ("displayMode", Whole(0)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("UIPasteConfiguration"),
        &[
            ("initForAcceptingClass:", init_for_class as usize),
            ("initWithTypeIdentifiersForAcceptingClass:", init_for_class as usize),
            ("addAcceptableTypeIdentifiers:", add_types as usize),
            ("addTypeIdentifiersForAcceptingClass:", add_class as usize),
        ],
    );
    methods(
        runtime::class_named("UIResponder"),
        &[
            ("pasteConfiguration", configuration as usize),
            ("setPasteConfiguration:", set_configuration as usize),
            ("canPasteItemProviders:", can_paste as usize),
            ("pasteItemProviders:", paste_nothing as usize),
        ],
    );
    for class in ["UITextField", "UITextView"] {
        methods(
            runtime::class_named(class),
            &[
                ("pasteDelegate", paste_delegate as usize),
                ("setPasteDelegate:", set_paste_delegate as usize),
                ("canPasteItemProviders:", text_can_paste as usize),
                ("pasteItemProviders:", text_paste as usize),
            ],
        );
    }
    methods(
        runtime::class_named("UITextPasteItem"),
        &[
            ("setStringResult:", set_string as usize),
            ("setAttributedStringResult:", set_attributed as usize),
            ("setAttachmentResult:", set_attachment as usize),
            ("setNoResult", set_nothing as usize),
            ("setDefaultResult", set_default as usize),
        ],
    );
    register_control();
}

// ----- Configurations -----

/// The kinds a class says it can be read from.
fn kinds_of_class(class: Id) -> Vec<Id> {
    let name = "readableTypeIdentifiersForItemProvider";
    if class != 0 && runtime::responds(class, name) {
        return collections::array_items(runtime::send(class, name, &[]));
    }
    Vec::new()
}

fn accept(this: Id, more: &[Id]) {
    let mut all = match get_id(this, "acceptableTypeIdentifiers") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    for &kind in more {
        let known = all
            .iter()
            .any(|&one| runtime::send(one, "isEqual:", &[kind]) & 0xFF != 0);
        if !known {
            all.push(kind);
        }
    }
    property_set_object(this, "acceptableTypeIdentifiers", collections::array_autoreleased(&all));
}

extern "C" fn init_for_class(this: Id, _: Sel, class: Id) -> Id {
    accept(this, &kinds_of_class(class));
    this
}

extern "C" fn add_types(this: Id, _: Sel, kinds: Id) {
    accept(this, &collections::array_items(kinds));
}

extern "C" fn add_class(this: Id, _: Sel, class: Id) {
    accept(this, &kinds_of_class(class));
}

// ----- Responders -----

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, "pasteConfiguration")
}

extern "C" fn set_configuration(this: Id, _: Sel, configuration: Id) {
    let copy = match configuration {
        0 => 0,
        configuration if runtime::responds(configuration, "copy") => runtime::send(configuration, "copy", &[]),
        configuration => counted::retain(configuration),
    };
    property_set_object(this, "pasteConfiguration", copy);
    counted::release(copy);
}

fn offers(provider: Id, kind: Id) -> bool {
    runtime::send(provider, "hasItemConformingToTypeIdentifier:", &[kind]) & 0xFF != 0
}

extern "C" fn can_paste(this: Id, _: Sel, providers: Id) -> bool {
    let configuration = runtime::send(this, "pasteConfiguration", &[]);
    if configuration == 0 || providers == 0 {
        return false;
    }
    let kinds = match get_id(configuration, "acceptableTypeIdentifiers") {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    collections::array_items(providers)
        .into_iter()
        .any(|provider| kinds.iter().any(|&kind| offers(provider, kind)))
}

/// A responder of the program's own says what pasting does.
extern "C" fn paste_nothing(_: Id, _: Sel, _providers: Id) {}

extern "C" fn text_can_paste(this: Id, _: Sel, providers: Id) -> bool {
    let editable = get_flag(this, "editable", true);
    let kind = string::hand_out("public.text");
    let plain = string::hand_out("public.utf8-plain-text");
    editable
        && providers != 0
        && collections::array_items(providers)
            .into_iter()
            .any(|provider| offers(provider, kind) || offers(provider, plain))
}

// ----- Pasting into text -----

extern "C" fn paste_delegate(this: Id, _: Sel) -> Id {
    get_id(this, "pasteDelegate")
}

extern "C" fn set_paste_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "pasteDelegate", delegate as u64);
}

fn hears(view: Id, name: &str) -> Option<Id> {
    let delegate = get_id(view, "pasteDelegate");
    (delegate != 0 && runtime::responds(delegate, name)).then_some(delegate)
}

/// Pastes the clipboard into a view whose paste delegate shapes it; whether there is such a delegate.
pub(in crate::apple::screens::controls) fn paste_through_delegate(view: Id) -> bool {
    if get_id(view, "pasteDelegate") == 0 {
        return false;
    }
    let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
    let providers = runtime::send(board, "itemProviders", &[]);
    text_paste(view, runtime::sel("pasteItemProviders:"), providers);
    true
}

fn usual_look(view: Id) -> Id {
    let name = match runtime::responds(view, "typingAttributes") {
        true => "typingAttributes",
        false => "defaultTextAttributes",
    };
    match runtime::responds(view, name) {
        true => runtime::send(view, name, &[]),
        false => 0,
    }
}

/// Each provider becomes a paste item that the delegate, or we, gives a result; all together are then pasted.
extern "C" fn text_paste(this: Id, _: Sel, providers: Id) {
    let providers = collections::array_items(providers);
    if providers.is_empty() || !get_flag(this, "editable", true) {
        return;
    }
    let job = runtime::send(runtime::class_named("NSObject"), "new", &[]);
    property_set(job, "view", this as u64);
    let items: Vec<Id> = providers
        .into_iter()
        .map(|provider| {
            let item = runtime::alloc_instance(runtime::class_named("UITextPasteItem"));
            property_set_object(item, "itemProvider", provider);
            property_set_object(item, "defaultAttributes", usual_look(this));
            property_set_object(item, "job", job);
            counted::autorelease(item)
        })
        .collect();
    let list = collections::array_from(&items);
    property_set_object(job, "items", list);
    counted::release(list);
    property_set(job, "waiting", items.len() as u64);
    counted::retain(this);
    let name = "textPasteConfigurationSupporting:transformPasteItem:";
    for item in items {
        match hears(this, name) {
            Some(delegate) => {
                runtime::send(delegate, name, &[this, item]);
            }
            None => set_default(item, runtime::sel("setDefaultResult")),
        }
    }
}

// ----- Paste items -----

/// Gives an item its result (owned by the caller, 0 for none); the last one in starts the paste.
fn answer(item: Id, result: Id) {
    let job = get_id(item, "job");
    if job == 0 {
        return;
    }
    counted::retain(job);
    property_set_object(item, "result", result);
    property_set_object(item, "job", 0);
    let left = property_get(job, "waiting").unwrap_or(0).saturating_sub(1);
    property_set(job, "waiting", left);
    if left == 0 {
        later(move || {
            finish(job);
            counted::release(job);
        });
    } else {
        counted::release(job);
    }
}

fn attributed(text: Id, attributes: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSAttributedString"), "alloc", &[]);
    counted::autorelease(runtime::send(made, "initWithString:attributes:", &[text, attributes]))
}

extern "C" fn set_string(this: Id, _: Sel, text: Id) {
    let result = match text {
        0 => 0,
        text => attributed(text, get_id(this, "defaultAttributes")),
    };
    answer(this, result);
}

extern "C" fn set_attributed(this: Id, _: Sel, text: Id) {
    answer(this, text);
}

extern "C" fn set_attachment(this: Id, _: Sel, attachment: Id) {
    let result = match attachment {
        0 => 0,
        attachment => {
            let class = runtime::class_named("NSAttributedString");
            runtime::send(class, "attributedStringWithAttachment:", &[attachment])
        }
    };
    answer(this, result);
}

extern "C" fn set_nothing(this: Id, _: Sel) {
    answer(this, 0);
}

/// The provider's text, in the view's usual look.
extern "C" fn set_default(this: Id, _: Sel) {
    let provider = get_id(this, "itemProvider");
    counted::retain(this);
    let answer_with = answer_block(Box::new(move |[text, _, _]| {
        let result = match text {
            0 => 0,
            text => counted::retain(attributed(text, get_id(this, "defaultAttributes"))),
        };
        answer(this, result);
        counted::release(result);
        counted::release(this);
    }));
    let class = runtime::class_named("NSString");
    runtime::send(provider, "loadObjectOfClass:completionHandler:", &[class, answer_with]);
    crate::apple_system::mach::block_release(answer_with as *mut _);
}

/// Combines the items' results and puts them over the selection, asking the delegate at each step it takes.
fn finish(job: Id) {
    let view = get_id(job, "view");
    let strings: Vec<Id> = collections::array_items(get_id(job, "items"))
        .into_iter()
        .map(|item| get_id(item, "result"))
        .filter(|&result| result != 0)
        .collect();
    if view == 0 || strings.is_empty() {
        counted::release(view);
        return;
    }
    let range = runtime::send(view, "selectedTextRange", &[]);
    let list = collections::array_autoreleased(&strings);
    let name = "textPasteConfigurationSupporting:combineItemAttributedStrings:forRange:";
    let whole = match hears(view, name) {
        Some(delegate) => runtime::send(delegate, name, &[view, list, range]),
        None => joined(&strings),
    };
    let name = "textPasteConfigurationSupporting:shouldAnimatePasteOfAttributedString:toRange:";
    if let Some(delegate) = hears(view, name) {
        // The paste appears at once either way.
        runtime::send(delegate, name, &[view, whole, range]);
    }
    let name = "textPasteConfigurationSupporting:performPasteOfAttributedString:toRange:";
    match hears(view, name) {
        Some(delegate) => {
            runtime::send(delegate, name, &[view, whole, range]);
        }
        None => {
            if whole != 0 {
                runtime::send(view, "replaceRange:withAttributedText:", &[range, whole]);
            }
        }
    }
    counted::release(view);
}

fn joined(strings: &[Id]) -> Id {
    let class = runtime::class_named("NSMutableAttributedString");
    let whole = counted::autorelease(runtime::send(class, "new", &[]));
    for &one in strings {
        runtime::send(whole, "appendAttributedString:", &[one]);
    }
    whole
}

// ----- UIPasteControl -----

fn register_control() {
    let class = view_class("UIPasteControl", "UIControl");
    methods(
        class,
        &[
            ("initWithConfiguration:", init_with_configuration as usize),
            ("initWithFrame:", init_with_frame as usize),
            ("configuration", control_configuration as usize),
            ("target", target as usize),
            ("setTarget:", set_target as usize),
            ("intrinsicContentSize", content_size as usize),
            ("layoutSubviews", lay_out as usize),
            ("_pasteTapped:", tapped as usize),
        ],
    );
}

extern "C" fn init_with_configuration(this: Id, selector: Sel, configuration: Id) -> Id {
    let frame = Rect::new(0.0, 0.0, BUTTON.width, BUTTON.height);
    let made = init_with_frame(this, selector, frame);
    property_set_object(made, "configuration", configuration);
    made
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let made = crate::apple::screens::controls::helpers::super_init_frame(this, "UIControl", frame);
    let parts = [made, runtime::sel("_pasteTapped:"), TOUCHED];
    runtime::send(made, "addTarget:action:forControlEvents:", &parts);
    made
}

extern "C" fn control_configuration(this: Id, _: Sel) -> Id {
    let known = get_id(this, "configuration");
    if known != 0 {
        return known;
    }
    let made = runtime::send(runtime::class_named("UIPasteControlConfiguration"), "new", &[]);
    property_set_object(this, "configuration", made);
    counted::release(made);
    made
}

extern "C" fn target(this: Id, _: Sel) -> Id {
    get_id(this, "target")
}

extern "C" fn set_target(this: Id, _: Sel, target: Id) {
    property_set(this, "target", target as u64);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn content_size(_: Id, _: Sel) -> Size {
    BUTTON
}

/// The words and colors of the button, dimmed while its target could take nothing from the clipboard.
extern "C" fn lay_out(this: Id, selector: Sel) {
    let mut label = get_id(this, "pasteWords");
    if label == 0 {
        label = new_view_named("UILabel", Rect::default());
        runtime::send(label, "setText:", &[string::hand_out("Paste")]);
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setUserInteractionEnabled:", &[0]);
        runtime::send(this, "addSubview:", &[label]);
        property_set(this, "pasteWords", label as u64);
        counted::release(label);
    }
    let bounds: Rect = ask(this, "bounds");
    set_frame(label, bounds);
    let configuration = control_configuration(this, selector);
    let color = |key: &'static str, usual: &str| match get_id(configuration, key) {
        0 => runtime::send(runtime::class_named("UIColor"), usual, &[]),
        chosen => chosen,
    };
    let ground = color("baseBackgroundColor", "systemBlueColor");
    runtime::send(this, "setBackgroundColor:", &[ground]);
    let letters = color("baseForegroundColor", "whiteColor");
    runtime::send(label, "setTextColor:", &[letters]);
    let layer = runtime::send(this, "layer", &[]);
    crate::apple::graphics::layers::send_struct(layer, "setCornerRadius:", bounds.size.height / 2.0);
    let taker = target(this, selector);
    if taker != 0 {
        let usable = runtime::send(taker, "canPasteItemProviders:", &[clipboard()]) & 0xFF != 0;
        runtime::send(this, "setEnabled:", &[usize::from(usable)]);
    }
}

fn clipboard() -> Id {
    let board = runtime::send(runtime::class_named("UIPasteboard"), "generalPasteboard", &[]);
    runtime::send(board, "itemProviders", &[])
}

extern "C" fn tapped(this: Id, selector: Sel, _sender: Id) {
    let taker = target(this, selector);
    if taker == 0 {
        return;
    }
    let providers = clipboard();
    if runtime::send(taker, "canPasteItemProviders:", &[providers]) & 0xFF != 0 {
        runtime::send(taker, "pasteItemProviders:", &[providers]);
    }
}
