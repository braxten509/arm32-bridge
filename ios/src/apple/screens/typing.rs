//! First-responder editing and virtual keyboard notifications.
//!
//! Used by `apple::register`, `core_data::foundation` (`NOTIFICATIONS`), `graphics::pictures`,
//! `loader::{android, java_text}`, and screen touch tests (`TEST_LOCK`).
//!
//! Uses sibling `controls` and `views`, `core_data::{collections, foundation, run_loop, string}`,
//! `graphics::{drawing, geometry}`, `shared::{object, properties}`, `apple_objects::runtime`, and
//! `loader::symbols`.
//!
//! Main parts, in order: constants and statics, `Kind` descriptor, public keyboard and typing entry
//! points, private keyboard-slide and Objective-C responder handlers, and inline tests.

use std::cell::Cell;
#[cfg(feature = "own_tests")]
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::controls;
use super::views::{clear_focus, has_focus, responder_window, retained_first_responder, take_focus};
use crate::apple::shared::counted;

#[path = "typing_composing.rs"]
mod composing;
#[path = "typing_editing.rs"]
mod editing;
#[path = "typing_keyboard.rs"]
mod keyboard;

use crate::apple::core_data::{foundation, run_loop, string};
use crate::apple::graphics::geometry::Point;
#[cfg(feature = "own_tests")]
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::Registry;
pub(crate) use composing::refresh_snapshot;
pub use composing::{
    commit_java_text, finish_composing_java_text, set_composing_java_text, set_java_composing_region,
    set_java_selection, snapshot, ResponderSnapshot,
};
pub(crate) use editing::{offset_of, position_at, range_of, register_text_editing, selection, store_selection};
pub(crate) use keyboard::keyboard_height;
#[cfg(feature = "own_tests")]
pub(crate) use keyboard::keyboard_settled;
pub(super) use keyboard::shown_frame;
pub use keyboard::{keyboard_reaches, rebind_host, set_keyboard_screen};

/// Placeholder text is light grey (`UITextField`'s default colour).
pub const PLACEHOLDER: [f64; 4] = [0.7, 0.7, 0.7, 1.0];

/// Text editing notification names games may observe.
pub const NOTIFICATIONS: [&str; 6] = [
    FIELD.began,
    FIELD.changed,
    FIELD.ended,
    VIEW.began,
    VIEW.changed,
    VIEW.ended,
];

/// Serializes tests that change the key window, edit text, or deliver touches against shared UIKit state.
#[cfg(feature = "own_tests")]
pub static TEST_LOCK: Mutex<()> = Mutex::new(());

// `UIControlEvents` flags for text field editing.
const EDITING_DID_BEGIN: usize = 1 << 16;
const EDITING_CHANGED: usize = 1 << 17;
const EDITING_DID_END: usize = 1 << 18;
const EDITING_DID_END_ON_EXIT: usize = 1 << 19;

const FIELD: Kind = Kind {
    field: true,
    should_begin: "textFieldShouldBeginEditing:",
    did_begin: "textFieldDidBeginEditing:",
    should_change: "textField:shouldChangeCharactersInRange:replacementString:",
    did_change: None,
    should_end: "textFieldShouldEndEditing:",
    did_end: "textFieldDidEndEditing:",
    began: "UITextFieldTextDidBeginEditingNotification",
    changed: "UITextFieldTextDidChangeNotification",
    ended: "UITextFieldTextDidEndEditingNotification",
};

const VIEW: Kind = Kind {
    field: false,
    should_begin: "textViewShouldBeginEditing:",
    did_begin: "textViewDidBeginEditing:",
    should_change: "textView:shouldChangeTextInRange:replacementText:",
    did_change: Some("textViewDidChange:"),
    should_end: "textViewShouldEndEditing:",
    did_end: "textViewDidEndEditing:",
    began: "UITextViewTextDidBeginEditingNotification",
    changed: "UITextViewTextDidChangeNotification",
    ended: "UITextViewTextDidEndEditingNotification",
};

thread_local! {
    // This chooses a window for the host keyboard. The responder itself lives in that window's slot.
    static INPUT_WINDOW: Cell<Option<Id>> = const { Cell::new(None) };
    static TAKING_OVER: Cell<bool> = const { Cell::new(false) };
    static REMOVING: Cell<Id> = const { Cell::new(0) };
    static ASKING_TO_END: Cell<Id> = const { Cell::new(0) };
}

/// Delegate selectors and notification names for one kind of text input (`UITextField` or `UITextView`).
struct Kind {
    field: bool,
    should_begin: &'static str,
    did_begin: &'static str,
    should_change: &'static str,
    did_change: Option<&'static str>,
    should_end: &'static str,
    did_end: &'static str,
    began: &'static str,
    changed: &'static str,
    ended: &'static str,
}

/// Uses the window's weak responder slot while keeping the recipient alive through callouts.
fn with_keyboard_responder<T>(use_responder: impl FnOnce(Id) -> T) -> T {
    let object = INPUT_WINDOW.with(Cell::get).map_or(0, retained_first_responder);
    let result = use_responder(object);
    counted::release(object);
    result
}

/// Gives `use_responder` what the keyboard writes into, or 0.
pub(crate) fn with_responder(use_responder: impl FnOnce(Id)) {
    with_keyboard_responder(use_responder);
}

/// Shows again what a first responder wants at the bottom of the screen.
pub(crate) fn reload_input_views(object: Id) {
    if has_focus(object) {
        composing::refresh_snapshot(object);
        keyboard::show(object, responder_window(object));
    }
}

#[cfg(feature = "own_tests")]
pub(crate) fn first_responder() -> Id {
    with_keyboard_responder(|object| object)
}

/// Delivers UTF-16 text from the phone keyboard into the current first responder.
pub fn type_java_text(units: &[u16]) {
    type_text(&String::from_utf16_lossy(units));
}

/// Sends one committed string or one key action to the keyboard's responder.
pub fn type_text(text: &str) {
    if text.is_empty() {
        return;
    }
    with_keyboard_responder(|object| {
        if !accepts_keyboard(object) {
            return;
        }
        if text == "\u{8}" {
            runtime::send(object, "deleteBackward", &[]);
        } else if text == "\n" && kind_of(object).is_some_and(|kind| kind.field) {
            press_return(object);
        } else {
            let replacement = string::make(text);
            runtime::send(object, "insertText:", &[replacement]);
            counted::release(replacement);
        }
        composing::refresh_snapshot(object);
    });
}

/// An IME deletion counts UTF-16 units or code points, depending on the Android entry point.
pub fn delete_java_text(before: usize, after: usize, by_code_point: bool) {
    with_keyboard_responder(|object| {
        if kind_of(object).is_some() {
            editing::delete_surrounding(object, before, after, by_code_point);
        } else if accepts_keyboard(object) {
            composing::delete_custom_surrounding(object, before, after, by_code_point);
        }
        composing::refresh_snapshot(object);
    });
}

/// Schedules scripted PC typing from `IOS_TYPE="seconds:text;seconds:text"`.
///
/// In each entry, `\n` triggers the return key and `\b` deletes the previous character.
pub fn schedule_test_typing() {
    let Ok(list) = std::env::var("IOS_TYPE") else { return };
    let typed: Vec<(f64, String)> = list
        .split(';')
        .filter_map(|part| {
            let (time, text) = part.split_once(':')?;
            Some((
                time.trim().parse().ok()?,
                text.replace("\\n", "\n").replace("\\b", "\u{8}"),
            ))
        })
        .collect();
    std::thread::spawn(move || {
        let start = Instant::now();
        for (time, text) in typed {
            let wait = time - start.elapsed().as_secs_f64();
            if wait > 0.0 {
                std::thread::sleep(Duration::from_secs_f64(wait));
            }
            crate::log!("test typing {text:?}");
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let mut start = 0;
                for (index, key) in text.char_indices().filter(|&(_, key)| matches!(key, '\u{8}' | '\n')) {
                    type_text(&text[start..index]);
                    let end = index + key.len_utf8();
                    type_text(&text[index..end]);
                    start = end;
                }
                type_text(&text[start..]);
            })));
        }
    });
}

/// Registers first-responder and tap-to-edit methods on `UITextField` and `UITextView`.
pub fn register(_: &mut Registry) {
    let editing: &[(&str, usize)] = &[
        ("becomeFirstResponder", become_first_responder as usize),
        ("resignFirstResponder", resign_first_responder as usize),
        ("isFirstResponder", is_first_responder as usize),
        ("canBecomeFirstResponder", can_become_first_responder as usize),
        ("isEditing", is_first_responder as usize),
    ];
    for name in ["UITextField", "UITextView"] {
        methods(runtime::class_named(name), editing);
    }
    methods(
        runtime::class_named("UITextField"),
        &[("touchesEnded:withEvent:", field_touches_ended as usize)],
    );
}

fn is_instance(object: Id, name: &str) -> bool {
    let class = runtime::class_named(name);
    object != 0 && class != 0 && {
        let runtime_state = lock();
        runtime_state.is_subclass(runtime_state.class_of(object), class)
    }
}

fn kind_of(object: Id) -> Option<&'static Kind> {
    if is_instance(object, "UITextField") {
        Some(&FIELD)
    } else if is_instance(object, "UITextView") {
        Some(&VIEW)
    } else {
        None
    }
}

fn flag(object: Id, key: &'static str, default: bool) -> bool {
    property_get(object, key).map_or(default, |value| value != 0)
}

/// Sends a boolean delegate query, returning `true` when no delegate implements the selector.
fn ask(object: Id, name: &str, args: &[usize]) -> bool {
    let delegate = property_get(object, "delegate").unwrap_or(0) as Id;
    delegate == 0 || !runtime::responds(delegate, name) || runtime::send(delegate, name, args) & 0xFF != 0
}

fn tell(object: Id, name: &str, args: &[usize]) {
    let delegate = property_get(object, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, name) {
        runtime::send(delegate, name, args);
    }
}

fn notify(name: &str, object: Id) {
    foundation::post(name, object, 0);
}

fn editable(object: Id, kind: &Kind) -> bool {
    if kind.field {
        flag(object, "enabled", true)
    } else {
        flag(object, "editable", true)
    }
}

pub(super) fn accepts_keyboard(object: Id) -> bool {
    object != 0 && runtime::responds(object, "insertText:") && runtime::responds(object, "deleteBackward")
}

/// Keeps a visible keyboard in place while focus moves between text inputs.
pub(super) fn take_keyboard_focus(object: Id, window: Id) -> bool {
    let before = TAKING_OVER.with(|taking| taking.replace(true));
    let focused = take_focus(object, window);
    TAKING_OVER.with(|taking| taking.set(before));
    if focused {
        INPUT_WINDOW.with(|input| input.set(Some(window)));
        composing::clear_fallback_if_other(object);
        composing::refresh_snapshot(object);
        keyboard::show(object, window);
    } else if !before && with_keyboard_responder(|current| current == 0) {
        keyboard_focus_ended(window);
    }
    focused
}

pub(super) fn keyboard_focus_ended(window: Id) {
    if TAKING_OVER.with(Cell::get) {
        return;
    }
    if INPUT_WINDOW.with(Cell::get) == Some(window) {
        INPUT_WINDOW.with(|input| input.set(None));
        composing::clear_snapshot();
        keyboard::hide(window);
    }
}

/// Removal always ends editing, even if a delegate or responder override objects.
pub(super) fn resign_for_removal(object: Id) {
    let before = REMOVING.with(|removing| removing.replace(object));
    runtime::send(object, "resignFirstResponder", &[]);
    if kind_of(object).is_some() {
        resign_first_responder(object, 0);
    } else if has_focus(object) && (accepts_keyboard(object) || controls::input_views::has_input_views(object)) {
        keyboard_focus_ended(responder_window(object));
    }
    REMOVING.with(|removing| removing.set(before));
}

extern "C" fn become_first_responder(this: Id, _: Sel) -> bool {
    let Some(kind) = kind_of(this) else { return false };
    let window = responder_window(this);
    if has_focus(this) {
        return take_keyboard_focus(this, window);
    }
    if !editable(this, kind) || !ask(this, kind.should_begin, &[this]) {
        return false;
    }
    if responder_window(this) != window || !take_keyboard_focus(this, window) {
        return false;
    }
    if !has_focus(this) {
        return false;
    }
    if kind.field && flag(this, "clearsOnBeginEditing", false) {
        editing::put_text(this, "");
    }
    runtime::send(this, "setNeedsLayout", &[]);
    tell(this, kind.did_begin, &[this]);
    if kind.field {
        controls::send_actions(this, EDITING_DID_BEGIN, 0);
    }
    notify(kind.began, this);
    true
}

extern "C" fn resign_first_responder(this: Id, _: Sel) -> bool {
    let Some(kind) = kind_of(this) else { return true };
    if !has_focus(this) {
        return true;
    }
    let window = responder_window(this);
    let forced = REMOVING.with(Cell::get) == this;
    let asking = ASKING_TO_END.with(|asking| asking.replace(this));
    let allowed = if asking == this {
        forced
    } else {
        ask(this, kind.should_end, &[this]) || forced
    };
    ASKING_TO_END.with(|state| state.set(asking));
    if !allowed {
        return false;
    }
    if !clear_focus(this, window) {
        return true;
    }
    controls::end_formatting(this);
    keyboard_focus_ended(window);
    runtime::send(this, "setNeedsLayout", &[]);
    if kind.field {
        let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
        if runtime::responds(delegate, "textFieldDidEndEditing:reason:") {
            runtime::send(delegate, "textFieldDidEndEditing:reason:", &[this, 0]);
        } else {
            tell(this, kind.did_end, &[this]);
        }
        controls::send_actions(this, EDITING_DID_END, 0);
    } else {
        tell(this, kind.did_end, &[this]);
    }
    notify(kind.ended, this);
    true
}

/// Whether the keyboard writes into this text input.
pub(crate) fn is_edited(this: Id) -> bool {
    has_focus(this)
}

pub(super) fn is_editing(this: Id) -> bool {
    has_focus(this)
}

extern "C" fn is_first_responder(this: Id, _: Sel) -> bool {
    has_focus(this)
}

extern "C" fn can_become_first_responder(this: Id, _: Sel) -> bool {
    kind_of(this).is_some_and(|kind| editable(this, kind))
}

/// Starts editing when a tap finishes inside a `UITextField`.
extern "C" fn field_touches_ended(this: Id, selector: Sel, touches: Id, event: Id) {
    let tracking = runtime::send(this, "isTracking", &[]) & 0xFF != 0;
    let was_edited = has_focus(this);
    controls::control_touches_ended(this, selector, touches, event);
    if tracking && flag(this, "touchInside", false) {
        if touched_at(this, touches).is_some_and(|at| controls::is_on_clear(this, at)) {
            clear(this);
        } else {
            runtime::send(this, "becomeFirstResponder", &[]);
            if was_edited {
                field_tapped_again(this, runtime::send(touches, "anyObject", &[]));
            }
        }
    }
}

/// A field that is being edited offers its commands with a tap, and takes a word with two.
fn field_tapped_again(field: Id, touch: Id) {
    match runtime::send(touch, "tapCount", &[]) {
        2 => runtime::send(field, "select:", &[0]),
        3 => runtime::send(field, "selectAll:", &[0]),
        _ => 0,
    };
    controls::offer_text_commands(field);
}

/// Where in a field a touch is.
fn touched_at(field: Id, touches: Id) -> Option<Point> {
    let touch = runtime::send(touches, "anyObject", &[]);
    let selector = runtime::sel("locationInView:");
    let implementation = runtime::imp_for(touch, selector)?;
    // `-[UITouch locationInView:]` takes a view and returns a point.
    let method: extern "C" fn(Id, Sel, Id) -> Point = unsafe { std::mem::transmute(implementation) };
    Some(method(touch, selector, field))
}

/// The button at a field's right end: empties it, if its delegate agrees.
fn clear(field: Id) {
    if !ask(field, "textFieldShouldClear:", &[field]) {
        return;
    }
    editing::put_text(field, "");
    controls::send_actions(field, EDITING_CHANGED, 0);
    notify(FIELD.changed, field);
}

/// Handles the return key: asks `textFieldShouldReturn:`, then fires `EditingDidEndOnExit`.
fn press_return(field: Id) {
    if !ask(field, "textFieldShouldReturn:", &[field]) {
        return;
    }
    if controls::listens_for(field, EDITING_DID_END_ON_EXIT) {
        controls::send_actions(field, EDITING_DID_END_ON_EXIT, 0);
        runtime::send(field, "resignFirstResponder", &[]);
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::super::touch::{deliver_in, Phase};
    use super::*;
    use crate::apple::shared::object::define_class;
    use crate::loader::run;

    static HEARD: Mutex<Vec<String>> = Mutex::new(Vec::new());

    fn heard() -> Vec<String> {
        std::mem::take(&mut *HEARD.lock().unwrap())
    }

    fn new_view(class: &str, frame: Rect) -> Id {
        let object = runtime::send(runtime::class_named(class), "alloc", &[]);
        let selector = runtime::sel("initWithFrame:");
        let init: extern "C" fn(Id, Sel, Rect) -> Id =
            unsafe { std::mem::transmute(runtime::imp_for(object, selector).unwrap()) };
        init(object, selector, frame)
    }

    /// Verifies delegate-driven `UITextField` editing, control actions, and display formatting.
    ///
    /// A tap starts editing if the delegate agrees, typed characters pass through the delegate and
    /// fire `EditingChanged`, backspace and return behave like iOS, and password/placeholder looks
    /// match UIKit.
    #[own_test]
    fn text_fields_are_edited_through_their_delegate() {
        let _turn = TEST_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        extern "C" fn note(_this: Id, selector: Sel, _field: Id) -> bool {
            HEARD.lock().unwrap().push(lock().sel_name(selector));
            true
        }
        extern "C" fn change(_this: Id, _: Sel, _field: Id, location: usize, length: usize, text: Id) -> bool {
            let text = string::get(text);
            HEARD
                .lock()
                .unwrap()
                .push(format!("change {location},{length} \"{text}\""));
            text != "x"
        }
        extern "C" fn changed(_this: Id, _: Sel, _sender: Id, _event: Id) {
            HEARD.lock().unwrap().push("changed".into());
        }
        let delegate_class = define_class("TypingTestDelegate", "NSObject", 8);
        methods(
            delegate_class,
            &[
                ("textFieldShouldBeginEditing:", note as usize),
                ("textFieldDidBeginEditing:", note as usize),
                (
                    "textField:shouldChangeCharactersInRange:replacementString:",
                    change as usize,
                ),
                ("textFieldShouldReturn:", note as usize),
                ("textFieldDidEndEditing:", note as usize),
                ("changed:event:", changed as usize),
            ],
        );
        let delegate = runtime::send(runtime::send(delegate_class, "alloc", &[]), "init", &[]);
        let window = new_view("UIWindow", Rect::new(0.0, 0.0, 568.0, 320.0));
        crate::apple::screens::views::count_as_shown(window);
        let field = new_view("UITextField", Rect::new(10.0, 10.0, 200.0, 30.0));
        runtime::send(window, "addSubview:", &[field]);
        runtime::send(field, "setDelegate:", &[delegate]);
        runtime::send(field, "setPlaceholder:", &[string::make("Name")]);
        runtime::send(
            field,
            "addTarget:action:forControlEvents:",
            &[delegate, runtime::sel("changed:event:"), EDITING_CHANGED],
        );
        let shown = || controls::field_words(field).map(|(look, _)| (look.text, look.color));
        let text = || string::get(runtime::send(field, "text", &[]));
        assert_eq!(
            shown(),
            Some(("Name".to_string(), PLACEHOLDER)),
            "the placeholder, in grey"
        );

        // A tap starts editing.
        deliver_in(window, 701, Phase::Began, Point { x: 20.0, y: 20.0 });
        deliver_in(window, 701, Phase::Ended, Point { x: 20.0, y: 20.0 });
        assert_eq!(first_responder(), field);
        assert!(runtime::send(field, "isFirstResponder", &[]) & 0xFF != 0);
        assert_eq!(heard(), ["textFieldShouldBeginEditing:", "textFieldDidBeginEditing:"]);
        type_text("ab");
        type_text("x");
        assert_eq!(text(), "ab", "x refused by the delegate");
        assert_eq!(heard(), ["change 0,0 \"ab\"", "changed", "change 2,0 \"x\""]);
        type_text("\u{8}");
        assert_eq!(text(), "a");
        assert_eq!(heard(), ["change 1,1 \"\"", "changed"]);
        type_text("\n");
        assert_eq!(heard(), ["textFieldShouldReturn:"]);
        assert_eq!(text(), "a");
        assert_eq!(shown(), Some(("a".to_string(), [0.0, 0.0, 0.0, 1.0])));
        // From the phone keyboard through JNI UTF-16: an emoji is two UTF-16 units.
        assert!(
            crate::doors::screens::type_through_jni("😀"),
            "the string's characters were not released"
        );
        assert_eq!(text(), "a😀");
        assert_eq!(heard(), ["change 1,0 \"😀\"", "changed"]);
        assert!(crate::doors::screens::type_through_jni("\u{8}"));
        assert_eq!(text(), "a");
        assert_eq!(heard(), ["change 1,2 \"\"", "changed"]);
        type_text("bc");
        heard();
        let start = runtime::send(field, "beginningOfDocument", &[]);
        let middle = runtime::send(field, "positionFromPosition:offset:", &[start, 1]);
        let end = runtime::send(field, "positionFromPosition:offset:", &[start, 2]);
        let range = runtime::send(field, "textRangeFromPosition:toPosition:", &[middle, end]);
        runtime::send(field, "setSelectedTextRange:", &[range]);
        let family = "👩‍👩‍👧‍👦";
        type_text(family);
        assert_eq!(text(), format!("a{family}c"));
        assert_eq!(heard(), [format!("change 1,1 \"{family}\""), "changed".into()]);
        type_text("\u{8}");
        assert_eq!(text(), "ac");
        assert_eq!(heard(), ["change 1,11 \"\"", "changed"]);
        runtime::send(field, "setText:", &[string::make("a")]);
        runtime::send(field, "setSecureTextEntry:", &[1]);
        assert_eq!(shown().unwrap().0, "•", "a password shows dots");

        extern "C" fn refuse_end(this: Id, selector: Sel, field: Id) -> bool {
            note(this, selector, field);
            false
        }
        methods(delegate_class, &[("textFieldShouldEndEditing:", refuse_end as usize)]);
        let holder = new_view("UIView", Rect::new(0.0, 0.0, 568.0, 320.0));
        runtime::send(window, "addSubview:", &[holder]);
        runtime::send(holder, "addSubview:", &[field]);
        assert_eq!(first_responder(), field);
        assert_eq!(runtime::send(holder, "becomeFirstResponder", &[]) & 0xff, 0);
        assert_eq!(heard(), ["textFieldShouldEndEditing:"]);
        assert_eq!(first_responder(), field);
        runtime::send(holder, "removeFromSuperview", &[]);
        assert_eq!(heard(), ["textFieldShouldEndEditing:", "textFieldDidEndEditing:"]);
        assert_eq!(first_responder(), 0);
        type_text("z");
        assert_eq!(text(), "a", "nothing is being edited");
        // A disabled field can't be edited.
        runtime::send(field, "setEnabled:", &[0]);
        assert!(runtime::send(field, "becomeFirstResponder", &[]) & 0xFF == 0);
        assert!(heard().is_empty());
        assert_eq!(first_responder(), 0);
    }
}
