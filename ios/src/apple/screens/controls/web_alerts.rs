//! The boxes a page's script puts up in a `UIWebView`: a message, a question or a line to fill in.
//!
//! Used by `super::web_view_pages`. Uses `UIAlertView` by its own messages, so that the box looks and
//! behaves as any other, and `screens::web_pages::Answer` for what the script hears.
//!
//! Main parts, in order: `ask` and the box's answer.

use std::collections::HashMap;
use std::sync::Mutex;

use super::helpers::{text_of, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::web_pages::{quoted, Answer};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIAlertViewStylePlainTextInput`.
const WITH_FIELD: usize = 2;

/// The kind of each box on the screen and the script waiting for it, by the box's delegate.
static WAITING: Mutex<Option<HashMap<Id, (String, Answer)>>> = Mutex::new(None);

fn listener_class() -> Class {
    let known = runtime::class_named("GameBridgeWebAlert");
    if known != 0 {
        return known;
    }
    let class = define_class("GameBridgeWebAlert", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(class, &[("alertView:clickedButtonAtIndex:", chosen as usize)]);
    class
}

/// Puts up a box of a kind ("alert", "confirm" or "prompt") with its texts, a JSON list.
pub(super) fn ask(kind: &str, title: &str, texts: &str, answer: Answer) {
    let held = data::make(texts.as_bytes());
    let texts = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[held, 0, 0],
    );
    counted::release(held);
    let texts = if texts == 0 {
        Vec::new()
    } else {
        collections::array_items(texts)
    };
    let text = |place: usize| texts.get(place).copied().unwrap_or(0);
    let make = |class: Class| runtime::send(class, "alloc", &[]);
    let listener = runtime::send(make(listener_class()), "init", &[]);
    let first = if kind == "alert" { 0 } else { string::hand_out("Cancel") };
    let alert = runtime::send(
        make(runtime::class_named("UIAlertView")),
        "initWithTitle:message:delegate:cancelButtonTitle:otherButtonTitles:",
        &[string::hand_out(title), text(0), listener, first, 0],
    );
    runtime::send(alert, "addButtonWithTitle:", &[string::hand_out("OK")]);
    if kind == "prompt" {
        runtime::send(alert, "setAlertViewStyle:", &[WITH_FIELD]);
        let field = runtime::send(alert, "textFieldAtIndex:", &[0]);
        runtime::send(field, "setText:", &[text(1)]);
    }
    let mut waiting = WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    waiting
        .get_or_insert_with(HashMap::new)
        .insert(listener, (kind.to_string(), answer));
    drop(waiting);
    runtime::send(alert, "show", &[]);
    counted::release(alert);
}

extern "C" fn chosen(this: Id, _: Sel, alert: Id, button: isize) {
    let waiting = WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|waiting| waiting.remove(&this));
    let Some((kind, answer)) = waiting else {
        return;
    };
    // The first button is "Cancel", but for a message, which has only one.
    let agreed = button > 0;
    match kind.as_str() {
        "confirm" => answer.give(agreed.to_string()),
        "prompt" if agreed => {
            let field = runtime::send(alert, "textFieldAtIndex:", &[0]);
            answer.give(quoted(&text_of(runtime::send(field, "text", &[]))));
        }
        "prompt" => answer.give("null".to_string()),
        _ => answer.give(String::new()),
    }
    counted::autorelease(this);
}
