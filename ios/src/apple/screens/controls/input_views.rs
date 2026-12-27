//! A program's own keyboards: `inputView`, `inputAccessoryView`, `UIInputViewController` and `UIInputView`.
//!
//! Used by `screens::typing`, which shows them in place of the phone's keyboard, and `super::register`'s users.
//! Uses `super::helpers`, `screens::typing`, `core_data`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: what a responder wants shown, the host view, `register`, the input view controller, and
//! its `textDocumentProxy`.

use std::sync::Mutex;

use super::helpers::{call_block_later_releasing, new_view_named, set_frame, view_class};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIInputViewStyleKeyboard`
const KEYBOARD_STYLE: usize = 1;
const SYSTEM_GROUND: &str = "systemGray4Color";

/// What lies at the bottom of the screen while a responder with views of its own is being typed into.
struct Host {
    view: Id,
    /// The keyboard and the bar above it, and the controllers they came from; 0 where there is none.
    input: Id,
    accessory: Id,
    controllers: [Id; 2],
}

static HOST: Mutex<Host> = Mutex::new(Host {
    view: 0,
    input: 0,
    accessory: 0,
    controllers: [0; 2],
});
/// The responder for which the player asked for the phone's keyboard instead of the program's.
static PREFERS_SYSTEM: Mutex<Id> = Mutex::new(0);

fn host() -> std::sync::MutexGuard<'static, Host> {
    HOST.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ----- What a responder wants shown -----

fn answered(object: Id, name: &str) -> Id {
    match runtime::responds(object, name) {
        true => runtime::send(object, name, &[]),
        false => 0,
    }
}

/// The view and its controller (0 without one) that `object` asks for under these two names.
fn asked(object: Id, controller: &str, view: &str) -> (Id, Id) {
    // A text view's formatting panel stands where its keyboard would.
    let panel = match view {
        "inputView" => super::formatting::shown_for(object),
        _ => 0,
    };
    let wanted = match panel {
        0 => answered(object, controller),
        panel => panel,
    };
    match wanted {
        0 => (answered(object, view), 0),
        controller => (answered(controller, "view"), controller),
    }
}

/// Whether a responder that takes focus brings something to the bottom of the screen with it.
pub(crate) fn has_input_views(object: Id) -> bool {
    asked(object, "inputViewController", "inputView").0 != 0
        || asked(object, "inputAccessoryViewController", "inputAccessoryView").0 != 0
}

/// How high a keyboard or bar wants to be; 0 if it does not say.
fn height_of(view: Id) -> f64 {
    if view == 0 {
        return 0.0;
    }
    let frame: Rect = ask(view, "frame");
    if frame.size.height > 0.0 {
        return frame.size.height;
    }
    let size: Size = ask(view, "intrinsicContentSize");
    size.height.max(0.0)
}

/// What `show` found: the height of the program's own keyboard, if it has one, and of the bar above it.
pub(crate) struct Heights {
    pub(crate) keyboard: Option<f64>,
    pub(crate) bar: f64,
}

/// Puts the views `object` asks for into the window's bottom; `usual` is the keyboard height a view of none has.
pub(crate) fn show(object: Id, window: Id, usual: f64) -> Heights {
    let (mut input, mut input_controller) = asked(object, "inputViewController", "inputView");
    let (accessory, accessory_controller) = asked(object, "inputAccessoryViewController", "inputAccessoryView");
    {
        let mut preferred = PREFERS_SYSTEM.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if *preferred == object {
            (input, input_controller) = (0, 0);
        } else {
            *preferred = 0;
        }
    }
    if input == 0 && accessory == 0 {
        clear();
        return Heights {
            keyboard: None,
            bar: 0.0,
        };
    }
    put_up(window, input, accessory, [input_controller, accessory_controller]);
    let keyboard = (input != 0).then(|| match height_of(input) {
        height if height > 0.0 => height,
        _ => usual,
    });
    Heights {
        keyboard,
        bar: height_of(accessory),
    }
}

fn appear(controller: Id, names: [&str; 2]) {
    if controller != 0 {
        for name in names {
            runtime::send(controller, name, &[0]);
        }
    }
}

fn put_up(window: Id, input: Id, accessory: Id, controllers: [Id; 2]) {
    let (view, old) = {
        let host = host();
        let old = (host.input, host.accessory, host.controllers);
        (host.view, old)
    };
    let view = match view {
        0 => new_view_named("_UIInputHost", Rect::default()),
        view => view,
    };
    for gone in [old.0, old.1] {
        if gone != 0 && gone != input && gone != accessory {
            runtime::send(gone, "removeFromSuperview", &[]);
        }
    }
    for controller in old.2 {
        if !controllers.contains(&controller) {
            appear(controller, ["viewWillDisappear:", "viewDidDisappear:"]);
        }
    }
    runtime::send(window, "addSubview:", &[view]);
    for part in [accessory, input] {
        if part != 0 {
            runtime::send(view, "addSubview:", &[part]);
        }
    }
    {
        let mut host = host();
        for part in [input, accessory].into_iter().chain(controllers) {
            counted::retain(part);
        }
        for part in [host.input, host.accessory].into_iter().chain(host.controllers) {
            counted::release(part);
        }
        *host = Host {
            view,
            input,
            accessory,
            controllers,
        };
    }
    for controller in controllers {
        if !old.2.contains(&controller) {
            appear(controller, ["viewWillAppear:", "viewDidAppear:"]);
        }
    }
}

/// Lays the host where the keyboard is now, in the window's points.
pub(crate) fn move_to(frame: Rect, bar: f64) {
    let (view, input, accessory) = {
        let host = host();
        (host.view, host.input, host.accessory)
    };
    if view == 0 {
        return;
    }
    let width = frame.size.width;
    set_frame(view, frame);
    if accessory != 0 {
        set_frame(accessory, Rect::new(0.0, 0.0, width, bar));
    }
    if input != 0 {
        set_frame(input, Rect::new(0.0, bar, width, (frame.size.height - bar).max(0.0)));
    }
}

/// Takes the program's views from the screen.
pub(crate) fn clear() {
    let old = std::mem::replace(
        &mut *host(),
        Host {
            view: 0,
            input: 0,
            accessory: 0,
            controllers: [0; 2],
        },
    );
    if old.view == 0 {
        return;
    }
    for controller in old.controllers {
        appear(controller, ["viewWillDisappear:", "viewDidDisappear:"]);
    }
    for part in [old.input, old.accessory] {
        if part != 0 {
            runtime::send(part, "removeFromSuperview", &[]);
        }
    }
    runtime::send(old.view, "removeFromSuperview", &[]);
    for part in [old.input, old.accessory, old.view].into_iter().chain(old.controllers) {
        counted::release(part);
    }
}

/// Tells a program's keyboard that the text it writes into changed.
pub(crate) fn text_changed(object: Id) {
    let controller = host().controllers[0];
    if controller == 0 || object == 0 {
        return;
    }
    let proxy = document_proxy(controller, 0);
    for name in ["textWillChange:", "textDidChange:", "selectionDidChange:"] {
        if runtime::responds(controller, name) {
            runtime::send(controller, name, &[proxy]);
        }
    }
}

// ----- Registration -----

pub(super) fn register() {
    let input_view = view_class("UIInputView", "UIView");
    methods(
        input_view,
        &[
            ("initWithFrame:inputViewStyle:", init_input_view as usize),
            ("inputViewStyle", input_view_style as usize),
            ("allowsSelfSizing", self_sizing as usize),
            ("setAllowsSelfSizing:", set_self_sizing as usize),
        ],
    );
    view_class("_UIInputHost", "UIView");
    register_controller();
    register_proxy();
    methods(
        runtime::class_named("UIResponder"),
        &[
            ("inputAssistantItem", assistant_item as usize),
            ("textInputMode", mode_of as usize),
            ("textInputContextIdentifier", no_identifier as usize),
            ("reloadInputViews", reload as usize),
        ],
    );
    for class in ["UITextField", "UITextView"] {
        methods(runtime::class_named(class), &[("reloadInputViews", reload as usize)]);
    }
    class_methods(
        runtime::class_named("UIResponder"),
        &[("clearTextInputContextIdentifier:", clear_identifier as usize)],
    );
}

extern "C" fn init_input_view(this: Id, _: Sel, frame: Rect, style: usize) -> Id {
    let made = super::helpers::call_rect(this, "initWithFrame:", frame);
    crate::apple::shared::properties::property_set(made, "inputViewStyle", style as u64);
    if style == KEYBOARD_STYLE {
        let gray = runtime::send(runtime::class_named("UIColor"), SYSTEM_GROUND, &[]);
        runtime::send(made, "setBackgroundColor:", &[gray]);
    }
    made
}

extern "C" fn input_view_style(this: Id, _: Sel) -> usize {
    property_get(this, "inputViewStyle").unwrap_or(0) as usize
}

extern "C" fn self_sizing(this: Id, _: Sel) -> bool {
    property_get(this, "allowsSelfSizing") == Some(1)
}

extern "C" fn set_self_sizing(this: Id, _: Sel, allowed: bool) {
    crate::apple::shared::properties::property_set(this, "allowsSelfSizing", u64::from(allowed));
}

/// The keyboard's language while this responder is the one typed into.
extern "C" fn mode_of(this: Id, selector: Sel) -> Id {
    if runtime::send(this, "isFirstResponder", &[]) & 0xFF == 0 {
        return 0;
    }
    input_mode(this, selector)
}

/// A program overrides this to have the keyboard's language remembered per screen; by itself there is no name.
extern "C" fn no_identifier(_this: Id, _: Sel) -> Id {
    0
}

/// The one keyboard language follows the device, so nothing is remembered under a name that could be cleared.
extern "C" fn clear_identifier(_: Class, _: Sel, _identifier: Id) {}

extern "C" fn assistant_item(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "inputAssistantItem") {
        return known as Id;
    }
    let made = runtime::send(runtime::class_named("UITextInputAssistantItem"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    property_set_object(this, "inputAssistantItem", made);
    counted::release(made);
    made
}

extern "C" fn reload(this: Id, _: Sel) {
    typing::reload_input_views(this);
}

// ----- UIInputViewController -----

fn register_controller() {
    let controller = define_class("UIInputViewController", "UIViewController", 8);
    let nothing = stubs::return_nothing as usize;
    methods(
        controller,
        &[
            ("loadView", load_view as usize),
            ("inputView", input_view_of as usize),
            ("setInputView:", set_input_view as usize),
            ("textDocumentProxy", document_proxy as usize),
            ("primaryLanguage", primary_language as usize),
            ("setPrimaryLanguage:", set_primary_language as usize),
            ("hasDictationKey", dictation_key as usize),
            ("setHasDictationKey:", set_dictation_key as usize),
            ("hasFullAccess", stubs::return_false as usize),
            ("needsInputModeSwitchKey", stubs::return_false as usize),
            ("dismissKeyboard", dismiss_keyboard as usize),
            ("advanceToNextInputMode", next_input_mode as usize),
            ("handleInputModeListFromView:withEvent:", mode_list as usize),
            ("requestSupplementaryLexiconWithCompletion:", lexicon as usize),
            ("selectionWillChange:", nothing),
            ("selectionDidChange:", nothing),
            ("textWillChange:", nothing),
            ("textDidChange:", nothing),
        ],
    );
}

extern "C" fn load_view(this: Id, _: Sel) {
    let view = runtime::send(runtime::class_named("UIInputView"), "alloc", &[]);
    let view = init_input_view(view, 0, Rect::default(), KEYBOARD_STYLE);
    runtime::send(this, "setView:", &[view]);
    counted::release(view);
}

extern "C" fn input_view_of(this: Id, _: Sel) -> Id {
    runtime::send(this, "view", &[])
}

extern "C" fn set_input_view(this: Id, _: Sel, view: Id) {
    runtime::send(this, "setView:", &[view]);
}

extern "C" fn primary_language(this: Id, _: Sel) -> Id {
    property_get(this, "primaryLanguage").unwrap_or(0) as Id
}

extern "C" fn set_primary_language(this: Id, _: Sel, language: Id) {
    property_set_object(this, "primaryLanguage", language);
}

extern "C" fn dictation_key(this: Id, _: Sel) -> bool {
    property_get(this, "hasDictationKey") == Some(1)
}

extern "C" fn set_dictation_key(this: Id, _: Sel, has: bool) {
    crate::apple::shared::properties::property_set(this, "hasDictationKey", u64::from(has));
}

extern "C" fn dismiss_keyboard(_: Id, _: Sel) {
    typing::with_responder(|responder| {
        if responder != 0 {
            runtime::send(responder, "resignFirstResponder", &[]);
        }
    });
}

/// The next keyboard after a program's own is the phone's.
extern "C" fn next_input_mode(_: Id, _: Sel) {
    typing::with_responder(|responder| {
        if responder != 0 {
            *PREFERS_SYSTEM.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = responder;
            typing::reload_input_views(responder);
        }
    });
}

extern "C" fn mode_list(this: Id, selector: Sel, _view: Id, event: Id) {
    // `UITouchPhaseEnded`: the finger that lifts chooses.
    const ENDED: usize = 3;
    let touches = match event {
        0 => 0,
        event => runtime::send(event, "allTouches", &[]),
    };
    let touch = match touches {
        0 => 0,
        touches => runtime::send(touches, "anyObject", &[]),
    };
    if touch != 0 && runtime::send(touch, "phase", &[]) == ENDED {
        next_input_mode(this, selector);
    }
}

/// The player has no word replacements of their own, so the lexicon is empty.
extern "C" fn lexicon(_: Id, _: Sel, completion: usize) {
    let made = runtime::send(runtime::class_named("UILexicon"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    call_block_later_releasing(completion, [made, 0, 0], vec![made]);
}

// ----- textDocumentProxy -----

extern "C" fn document_proxy(this: Id, _: Sel) -> Id {
    if let Some(known) = property_get(this, "textDocumentProxy") {
        return known as Id;
    }
    let made = runtime::alloc_instance(runtime::class_named("_UITextDocumentProxy"));
    property_set_object(this, "textDocumentProxy", made);
    counted::release(made);
    made
}

fn register_proxy() {
    let proxy = define_class("_UITextDocumentProxy", "NSObject", 8);
    let trait_value = written_trait as usize;
    methods(
        proxy,
        &[
            ("insertText:", insert as usize),
            ("deleteBackward", delete as usize),
            ("hasText", has_text as usize),
            ("documentContextBeforeInput", before as usize),
            ("documentContextAfterInput", after as usize),
            ("selectedText", selected as usize),
            ("documentInputMode", input_mode as usize),
            ("documentIdentifier", identifier as usize),
            ("adjustTextPositionByCharacterOffset:", adjust as usize),
            ("setMarkedText:selectedRange:", set_marked as usize),
            ("unmarkText", unmark as usize),
            ("keyboardType", trait_value),
            ("returnKeyType", trait_value),
            ("keyboardAppearance", trait_value),
            ("autocapitalizationType", trait_value),
            ("autocorrectionType", trait_value),
            ("spellCheckingType", trait_value),
            ("smartQuotesType", trait_value),
            ("smartDashesType", trait_value),
            ("smartInsertDeleteType", trait_value),
            ("enablesReturnKeyAutomatically", trait_value),
            ("isSecureTextEntry", trait_value),
            ("textContentType", trait_value),
            ("passwordRules", trait_value),
        ],
    );
}

/// What the responder being typed into says of how it wants to be written to.
extern "C" fn written_trait(_: Id, selector: Sel) -> usize {
    let name = runtime::lock().sel_name(selector);
    let mut value = 0;
    typing::with_responder(|responder| {
        if runtime::responds(responder, &name) {
            value = runtime::send(responder, &name, &[]);
        }
    });
    value
}

extern "C" fn insert(_: Id, _: Sel, text: Id) {
    if text != 0 {
        typing::type_text(&string::get(text));
    }
}

extern "C" fn delete(_: Id, _: Sel) {
    typing::type_text("\u{8}");
}

extern "C" fn has_text(_: Id, _: Sel) -> bool {
    let mut has = false;
    typing::with_responder(|responder| {
        has = runtime::responds(responder, "hasText") && runtime::send(responder, "hasText", &[]) & 0xFF != 0;
    });
    has
}

/// The text of a `UITextInput` between two of its positions, or nothing.
fn text_between(input: Id, from: Id, to: Id) -> Id {
    if from == 0 || to == 0 {
        return 0;
    }
    let range = runtime::send(input, "textRangeFromPosition:toPosition:", &[from, to]);
    if range == 0 {
        return 0;
    }
    let text = runtime::send(input, "textInRange:", &[range]);
    if text == 0 || string::units(text).is_empty() {
        0
    } else {
        text
    }
}

/// Runs `read` with the responder and its selection, if it is a `UITextInput`.
fn with_selection(read: impl FnOnce(Id, Id) -> Id) -> Id {
    let mut answer = 0;
    typing::with_responder(|responder| {
        if runtime::responds(responder, "selectedTextRange") {
            let range = runtime::send(responder, "selectedTextRange", &[]);
            if range != 0 {
                answer = read(responder, range);
            }
        }
    });
    answer
}

extern "C" fn before(_: Id, _: Sel) -> Id {
    with_selection(|input, range| {
        let start = runtime::send(input, "beginningOfDocument", &[]);
        text_between(input, start, runtime::send(range, "start", &[]))
    })
}

extern "C" fn after(_: Id, _: Sel) -> Id {
    with_selection(|input, range| {
        let end = runtime::send(input, "endOfDocument", &[]);
        text_between(input, runtime::send(range, "end", &[]), end)
    })
}

extern "C" fn selected(_: Id, _: Sel) -> Id {
    with_selection(|input, range| {
        text_between(
            input,
            runtime::send(range, "start", &[]),
            runtime::send(range, "end", &[]),
        )
    })
}

extern "C" fn input_mode(_: Id, _: Sel) -> Id {
    runtime::send(runtime::class_named("UITextInputMode"), "currentInputMode", &[])
}

/// One for each text written into, the same for as long as it lives.
extern "C" fn identifier(_: Id, _: Sel) -> Id {
    let mut answer = 0;
    typing::with_responder(|responder| {
        if responder == 0 {
            return;
        }
        answer = match property_get(responder, "documentIdentifier") {
            Some(known) => known as Id,
            None => {
                let made = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
                property_set_object(responder, "documentIdentifier", made);
                made
            }
        };
    });
    answer
}

extern "C" fn adjust(_: Id, _: Sel, offset: isize) {
    with_selection(|input, range| {
        let from = runtime::send(range, "start", &[]);
        let to = runtime::send(input, "positionFromPosition:offset:", &[from, offset as usize]);
        if to != 0 {
            let caret = runtime::send(input, "textRangeFromPosition:toPosition:", &[to, to]);
            runtime::send(input, "setSelectedTextRange:", &[caret]);
        }
        0
    });
}

extern "C" fn set_marked(_: Id, _: Sel, text: Id, location: usize, length: usize) {
    typing::with_responder(|responder| {
        if runtime::responds(responder, "setMarkedText:selectedRange:") {
            runtime::send(responder, "setMarkedText:selectedRange:", &[text, location, length]);
        }
    });
}

extern "C" fn unmark(_: Id, _: Sel) {
    typing::with_responder(|responder| {
        if runtime::responds(responder, "unmarkText") {
            runtime::send(responder, "unmarkText", &[]);
        }
    });
}
