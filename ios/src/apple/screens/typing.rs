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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::controls;
use super::views::screen_points;
use crate::apple::core_data::{collections, foundation, run_loop, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::symbols::Registry;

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
#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

/// How long the keyboard takes to slide in or out (UIKit's 0.25 s).
const KEYBOARD_ANIMATION: f64 = 0.25;
const PORTRAIT_KEYBOARD_HEIGHT: f64 = 216.0;
const LANDSCAPE_KEYBOARD_HEIGHT: f64 = 162.0;
const KEYBOARD_ANIMATION_CURVE: i64 = 7;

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

static FIRST_RESPONDER: AtomicUsize = AtomicUsize::new(0);
/// The text input whose whole text is selected (`selectAll:`), so the next key replaces it; `0` for none.
static ALL_SELECTED: AtomicUsize = AtomicUsize::new(0);
/// The phone app's keyboard callback: shown (`true`) while something is edited.
static KEYBOARD: OnceLock<fn(bool)> = OnceLock::new();
/// Whether the keyboard is up, as reported via `UIKeyboard` notifications.
static KEYBOARD_UP: AtomicBool = AtomicBool::new(false);
/// Sequence numbers for keyboard slide transitions and the latest completed slide.
static KEYBOARD_SLIDE: AtomicUsize = AtomicUsize::new(0);
static KEYBOARD_SLID: AtomicUsize = AtomicUsize::new(0);

/// The phone keyboard's real height in points and whether that was in portrait; `None` until it first shows.
static KEYBOARD_HEIGHT: Mutex<Option<(bool, f64)>> = Mutex::new(None);

thread_local! {
    /// Set while one text input takes over from another so the keyboard stays up.
    static TAKING_OVER: Cell<bool> = const { Cell::new(false) };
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

/// Installs the Android host callback used to show or hide the on-screen keyboard.
pub fn set_keyboard_screen(show: fn(bool)) {
    let _ = KEYBOARD.set(show);
}

/// Takes the real top edge of the phone's keyboard (points from the screen's top) and tells the game when it moved.
///
/// UIKit does the same when its keyboard changes size: it posts the show notifications again with the new frame.
pub fn keyboard_reaches(top: f64) {
    let (wide, high, _) = screen_points();
    let height = high - top;
    if height < 1.0 {
        return;
    }
    let before = keyboard_frame(true);
    *KEYBOARD_HEIGHT.lock().unwrap() = Some((wide < high, height));
    if KEYBOARD_UP.load(Ordering::SeqCst) && (before.size.height - height).abs() > 0.5 {
        slide_keyboard(true, before);
    }
}

/// Marks the active keyboard slide transition as settled immediately for tests.
#[cfg(test)]
pub(crate) fn keyboard_settled() {
    slide_done(KEYBOARD_SLIDE.load(Ordering::SeqCst));
}

/// Returns the object currently being edited (`0` when nothing is first responder).
pub fn first_responder() -> Id {
    FIRST_RESPONDER.load(Ordering::Relaxed) as Id
}

/// Selects the whole text of the input being edited: the next key typed replaces it.
pub fn select_all(object: Id) {
    if object != 0 && object == first_responder() && !text_of(object).is_empty() {
        ALL_SELECTED.store(object, Ordering::Relaxed);
    }
}

/// Types characters into the current first responder through its delegate.
///
/// Each character is validated through the delegate, which may refuse it; `\u{8}` deletes the
/// previous character and `\n` in a `UITextField` triggers the return key.
pub fn type_text(text: &str) {
    for letter in text.chars() {
        let object = first_responder();
        let Some(kind) = kind_of(object) else { return };
        if letter == '\n' && kind.field {
            press_return(object);
            continue;
        }
        let old = text_of(object);
        let end = old.encode_utf16().count();
        let all = ALL_SELECTED.swap(0, Ordering::Relaxed) == object;
        let (location, length, insert) = match letter {
            '\u{8}' if all => (0, end, String::new()),
            _ if all => (0, end, letter.to_string()),
            '\u{8}' => match old.chars().last() {
                Some(last) => (end - last.len_utf16(), last.len_utf16(), String::new()),
                None => continue,
            },
            _ => (end, 0, letter.to_string()),
        };
        if !ask(
            object,
            kind.should_change,
            &[object, location, length, string::make(&insert)],
        ) {
            continue;
        }
        let kept: Vec<u16> = old.encode_utf16().take(location).collect();
        let updated = String::from_utf16_lossy(&kept) + &insert;
        property_set(object, "text", string::make(&updated) as u64);
        if let Some(did_change) = kind.did_change {
            tell(object, did_change, &[object]);
        }
        if kind.field {
            controls::send_actions(object, EDITING_CHANGED, 0);
        }
        notify(kind.changed, object);
    }
}

/// Delivers UTF-16 text from the phone keyboard into the current first responder.
pub fn type_java_text(units: &[u16]) {
    type_text(&String::from_utf16_lossy(units));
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
            run_loop::post(run_loop::Work::Native(Box::new(move || type_text(&text))));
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

/// Shows or hides the phone keyboard once the change of first responder has settled.
fn keyboard_follows() {
    if let Some(&show) = KEYBOARD.get() {
        controls::later(move || show(first_responder() != 0));
    }
}

/// Computes the keyboard frame on screen: as tall as the phone's own keyboard, once that has shown this way up.
fn keyboard_frame(up: bool) -> Rect {
    let (wide, high, _) = screen_points();
    let portrait = wide < high;
    let height = match *KEYBOARD_HEIGHT.lock().unwrap() {
        Some((measured_portrait, height)) if measured_portrait == portrait => height,
        _ if portrait => PORTRAIT_KEYBOARD_HEIGHT,
        _ => LANDSCAPE_KEYBOARD_HEIGHT,
    };
    Rect::new(0.0, if up { high - height } else { high }, wide, height)
}

/// Builds the `userInfo` dictionary for `UIKeyboard` notifications of a move from `begin` to `end`.
fn keyboard_info(begin: Rect, end: Rect) -> Id {
    let rect_value = |rect: Rect| {
        let class = runtime::class_named("NSValue");
        let selector = runtime::sel("valueWithCGRect:");
        match runtime::imp_for(class as Id, selector) {
            Some(implementation) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect) -> Id>(implementation)(
                    class as Id,
                    selector,
                    rect,
                )
            },
            None => 0,
        }
    };
    let point_value = |rect: Rect| {
        let class = runtime::class_named("NSValue");
        let selector = runtime::sel("valueWithCGPoint:");
        let center = Point {
            x: rect.origin.x + rect.size.width / 2.0,
            y: rect.origin.y + rect.size.height / 2.0,
        };
        match runtime::imp_for(class as Id, selector) {
            Some(implementation) => unsafe {
                std::mem::transmute::<usize, extern "C" fn(Id, Sel, Point) -> Id>(implementation)(
                    class as Id,
                    selector,
                    center,
                )
            },
            None => 0,
        }
    };
    let entries = [
        ("UIKeyboardFrameBeginUserInfoKey", rect_value(begin)),
        ("UIKeyboardFrameEndUserInfoKey", rect_value(end)),
        (
            "UIKeyboardBoundsUserInfoKey",
            rect_value(Rect::new(0.0, 0.0, end.size.width, end.size.height)),
        ),
        ("UIKeyboardCenterBeginUserInfoKey", point_value(begin)),
        ("UIKeyboardCenterEndUserInfoKey", point_value(end)),
        (
            "UIKeyboardAnimationDurationUserInfoKey",
            collections::number_float(KEYBOARD_ANIMATION),
        ),
        (
            "UIKeyboardAnimationCurveUserInfoKey",
            collections::number_int(KEYBOARD_ANIMATION_CURVE),
        ),
    ];
    let pairs: Vec<(Id, Id)> = entries
        .iter()
        .filter(|(_, value)| *value != 0)
        .map(|&(key, value)| (string::make(key), value))
        .collect();
    collections::dictionary_from(&pairs)
}

/// Posts `UIKeyboardWillShow`/`WillHide` now and schedules `DidShow`/`DidHide` after the slide.
fn keyboard_moves(up: bool) {
    if KEYBOARD_UP.swap(up, Ordering::SeqCst) == up {
        // Another text input took over.
        controls::box_above_keyboard(first_responder(), keyboard_frame(true).size.height);
        return;
    }
    slide_keyboard(up, keyboard_frame(!up));
}

/// Posts the notifications of a slide from `begin` to where the keyboard now belongs, shown or hidden.
fn slide_keyboard(up: bool, begin: Rect) {
    let will = if up {
        "UIKeyboardWillShowNotification"
    } else {
        "UIKeyboardWillHideNotification"
    };
    let slide = KEYBOARD_SLIDE.fetch_add(1, Ordering::SeqCst) + 1;
    let info = keyboard_info(begin, keyboard_frame(up));
    foundation::post("UIKeyboardWillChangeFrameNotification", 0, info);
    foundation::post(will, 0, info);
    if up {
        controls::box_above_keyboard(first_responder(), keyboard_frame(true).size.height);
    } else {
        controls::box_back();
    }
    run_loop::post_after(KEYBOARD_ANIMATION, Box::new(move || slide_done(slide)));
}

/// Posts `UIKeyboardDidShow`/`DidHide` once for the latest keyboard slide.
fn slide_done(slide: usize) {
    if slide != KEYBOARD_SLIDE.load(Ordering::SeqCst) || KEYBOARD_SLID.swap(slide, Ordering::SeqCst) == slide {
        return;
    }
    let up = KEYBOARD_UP.load(Ordering::SeqCst);
    let did = if up {
        "UIKeyboardDidShowNotification"
    } else {
        "UIKeyboardDidHideNotification"
    };
    let info = keyboard_info(keyboard_frame(!up), keyboard_frame(up));
    foundation::post("UIKeyboardDidChangeFrameNotification", 0, info);
    foundation::post(did, 0, info);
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

fn text_of(object: Id) -> String {
    match property_get(object, "text").unwrap_or(0) as Id {
        0 => String::new(),
        text => string::get(text),
    }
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

extern "C" fn become_first_responder(this: Id, _: Sel) -> bool {
    let Some(kind) = kind_of(this) else { return false };
    if first_responder() == this {
        return true;
    }
    if !editable(this, kind) || !ask(this, kind.should_begin, &[this]) {
        return false;
    }
    let old = first_responder();
    if old != 0 {
        // Keep the keyboard up while one text input takes over from another.
        TAKING_OVER.with(|taking_over| taking_over.set(true));
        let resigned = runtime::send(old, "resignFirstResponder", &[]) & 0xFF != 0;
        TAKING_OVER.with(|taking_over| taking_over.set(false));
        if !resigned {
            return false;
        }
    }
    FIRST_RESPONDER.store(this, Ordering::Relaxed);
    ALL_SELECTED.store(0, Ordering::Relaxed);
    if kind.field && flag(this, "clearsOnBeginEditing", false) {
        property_set(this, "text", string::make("") as u64);
    }
    crate::log!(
        "{} {this:#x} is being edited (keyboard up)",
        string::describe_class_of(this)
    );
    keyboard_follows();
    runtime::send(this, "setNeedsLayout", &[]);
    tell(this, kind.did_begin, &[this]);
    if kind.field {
        controls::send_actions(this, EDITING_DID_BEGIN, 0);
    }
    notify(kind.began, this);
    keyboard_moves(true);
    true
}

extern "C" fn resign_first_responder(this: Id, _: Sel) -> bool {
    let Some(kind) = kind_of(this) else { return true };
    if first_responder() != this {
        return true;
    }
    if !ask(this, kind.should_end, &[this]) {
        return false;
    }
    FIRST_RESPONDER.store(0, Ordering::Relaxed);
    keyboard_follows();
    runtime::send(this, "setNeedsLayout", &[]);
    tell(this, kind.did_end, &[this]);
    if kind.field {
        controls::send_actions(this, EDITING_DID_END, 0);
    }
    notify(kind.ended, this);
    if !TAKING_OVER.with(Cell::get) {
        keyboard_moves(false);
    }
    true
}

extern "C" fn is_first_responder(this: Id, _: Sel) -> bool {
    first_responder() == this
}

extern "C" fn can_become_first_responder(this: Id, _: Sel) -> bool {
    kind_of(this).is_some_and(|kind| editable(this, kind))
}

/// Starts editing when a tap finishes inside a `UITextField`.
extern "C" fn field_touches_ended(this: Id, selector: Sel, touches: Id, event: Id) {
    let tracking = runtime::send(this, "isTracking", &[]) & 0xFF != 0;
    controls::control_touches_ended(this, selector, touches, event);
    if tracking && flag(this, "touchInside", false) {
        if touched_at(this, touches).is_some_and(|at| controls::is_on_clear(this, at)) {
            clear(this);
        } else {
            runtime::send(this, "becomeFirstResponder", &[]);
        }
    }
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
    property_set(field, "text", string::make("") as u64);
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

#[cfg(test)]
mod tests {
    use super::super::touch::{deliver_in, Phase};
    use super::*;
    use crate::apple::shared::object::define_class;
    use crate::loader::{java_text, run};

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
    #[test]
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
        type_text("abx");
        assert_eq!(text(), "ab", "x refused by the delegate");
        assert_eq!(
            heard(),
            [
                "change 0,0 \"a\"",
                "changed",
                "change 1,0 \"b\"",
                "changed",
                "change 2,0 \"x\""
            ]
        );
        type_text("\u{8}");
        assert_eq!(text(), "a");
        assert_eq!(heard(), ["change 1,1 \"\"", "changed"]);
        type_text("\n");
        assert_eq!(heard(), ["textFieldShouldReturn:"]);
        assert_eq!(text(), "a");
        assert_eq!(shown(), Some(("a".to_string(), [0.0, 0.0, 0.0, 1.0])));
        // From the phone keyboard through JNI UTF-16: an emoji is two UTF-16 units.
        assert!(
            java_text::type_through_jni("😀"),
            "the string's characters were not released"
        );
        assert_eq!(text(), "a😀");
        assert_eq!(heard(), ["change 1,0 \"😀\"", "changed"]);
        assert!(java_text::type_through_jni("\u{8}"));
        assert_eq!(text(), "a");
        assert_eq!(heard(), ["change 1,2 \"\"", "changed"]);
        runtime::send(field, "setSecureTextEntry:", &[1]);
        assert_eq!(shown().unwrap().0, "•", "a password shows dots");

        assert!(runtime::send(field, "resignFirstResponder", &[]) & 0xFF != 0);
        assert_eq!(heard(), ["textFieldDidEndEditing:"]);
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
