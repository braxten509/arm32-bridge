//! `SLComposeServiceViewController`, the standard compose screen many share extensions subclass.
//!
//! Used by `super::register`. Uses `core_data` strings and collections, `graphics` rectangles and `screens`.
//!
//! A card with Cancel and Post, the text (filled with what was shared), and a row for each configuration item.
//! The subclass's `isContentValid` decides whether Post works, and its `didSelectPost` does the posting.
//!
//! Main parts, in order: `register`, building the card, the text, and posting and cancelling.

use crate::apple::core_data::plist::Value;
use crate::apple::core_data::system_version::app_info;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::call_block_later;
use crate::apple::screens::views;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "SLComposeServiceViewController";
const ITEM_CLASS: &str = "SLComposeSheetConfigurationItem";
/// `UIControlEventTouchUpInside`.
const TAPPED: usize = 1 << 6;
/// `NSUserCancelledError`.
const CANCELLED: usize = 3072;
const CARD_WIDTH: f64 = 500.0;
const CARD_TOP: f64 = 60.0;
const MARGIN: f64 = 12.0;
const BAR: f64 = 48.0;
const TEXT_HEIGHT: f64 = 140.0;
const BUTTON_WIDTH: f64 = 80.0;

const ITEMS: &[Described] = &[Described {
    name: ITEM_CLASS,
    properties: &[
        ("title", Kind::Copied),
        ("value", Kind::Copied),
        ("valuePending", Kind::Flag(false)),
        ("tapHandler", Kind::Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(ITEMS);
    let class = define_class(CLASS, "UIViewController", 8);
    methods(
        class,
        &[
            ("viewDidLoad", view_did_load as usize),
            ("viewDidAppear:", view_did_appear as usize),
            ("textView", text_view as usize),
            ("contentText", content_text as usize),
            ("placeholder", placeholder as usize),
            ("setPlaceholder:", set_placeholder as usize),
            ("charactersRemaining", remaining as usize),
            ("setCharactersRemaining:", set_remaining as usize),
            ("autoCompletionViewController", completion_controller as usize),
            ("setAutoCompletionViewController:", set_completion_controller as usize),
            ("isContentValid", is_valid as usize),
            ("validateContent", validate as usize),
            ("textViewDidChange:", text_changed as usize),
            ("presentationAnimationDidFinish", nothing as usize),
            ("configurationItems", configuration_items as usize),
            ("reloadConfigurationItems", reload_items as usize),
            ("pushConfigurationViewController:", push as usize),
            ("popConfigurationViewController", pop as usize),
            ("didSelectPost", did_select_post as usize),
            ("didSelectCancel", did_select_cancel as usize),
            ("cancel", cancel as usize),
            ("gamebridgePost", post_tapped as usize),
            ("gamebridgeCancel", cancel as usize),
            ("gamebridgeRow:", row_tapped as usize),
        ],
    );
}

fn kept(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

/// A view of `class` at `frame` in `parent`, which holds it.
fn add(parent: Id, class: &str, frame: Rect) -> Id {
    let view = runtime::send(runtime::class_named(class), "alloc", &[]);
    let view = runtime::send(view, "init", &[]);
    send_struct(view, "setFrame:", frame);
    runtime::send(parent, "addSubview:", &[view]);
    counted::release(view);
    view
}

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

fn button(this: Id, parent: Id, frame: Rect, title: &str, action: &str) -> Id {
    let button = add(parent, "UIButton", frame);
    runtime::send(button, "setTitle:forState:", &[string::hand_out(title), 0]);
    runtime::send(button, "setTitleColor:forState:", &[color("systemBlueColor"), 0]);
    let selector = runtime::sel(action);
    runtime::send(button, "addTarget:action:forControlEvents:", &[this, selector, TAPPED]);
    button
}

/// The extension's name, else what it was made with.
fn name(this: Id) -> String {
    let title = runtime::send(this, "title", &[]);
    if title != 0 {
        return string::get(title);
    }
    let information = app_info();
    ["CFBundleDisplayName", "CFBundleName"]
        .iter()
        .find_map(|key| match information.and_then(|information| information.get(key)) {
            Some(Value::String(text)) if !text.is_empty() => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// What was shared as text, to start the text box with.
fn shared_text(this: Id) -> Id {
    let context = runtime::send(this, "extensionContext", &[]);
    if context == 0 {
        return 0;
    }
    let items = runtime::send(context, "inputItems", &[]);
    if items == 0 {
        return 0;
    }
    collections::array_items(items)
        .into_iter()
        .map(|item| runtime::send(item, "attributedContentText", &[]))
        .find(|&text| text != 0)
        .map_or(0, |text| runtime::send(text, "string", &[]))
}

extern "C" fn view_did_load(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    let (width, height, _) = views::reported_screen_points();
    send_struct(view, "setFrame:", Rect::new(0.0, 0.0, width, height));
    runtime::send(view, "setBackgroundColor:", &[color("darkGrayColor")]);
    let card_width = (width - MARGIN * 2.0).min(CARD_WIDTH);
    let frame = Rect::new((width - card_width) * 0.5, CARD_TOP, card_width, BAR + TEXT_HEIGHT);
    let card = add(view, "UIView", frame);
    runtime::send(card, "setBackgroundColor:", &[color("systemBackgroundColor")]);
    send_struct(runtime::send(card, "layer", &[]), "setCornerRadius:", MARGIN);
    runtime::send(card, "setClipsToBounds:", &[1]);
    button(
        this,
        card,
        Rect::new(0.0, 0.0, BUTTON_WIDTH, BAR),
        "Cancel",
        "gamebridgeCancel",
    );
    let post = button(
        this,
        card,
        Rect::new(card_width - BUTTON_WIDTH, 0.0, BUTTON_WIDTH, BAR),
        "Post",
        "gamebridgePost",
    );
    let title = add(
        card,
        "UILabel",
        Rect::new(BUTTON_WIDTH, 0.0, card_width - BUTTON_WIDTH * 2.0, BAR),
    );
    runtime::send(title, "setText:", &[string::hand_out(&name(this))]);
    runtime::send(title, "setTextAlignment:", &[1]);
    let text = add(
        card,
        "UITextView",
        Rect::new(MARGIN, BAR, card_width - MARGIN * 2.0, TEXT_HEIGHT - MARGIN),
    );
    let started = shared_text(this);
    if started != 0 {
        runtime::send(text, "setText:", &[started]);
    }
    runtime::send(text, "setDelegate:", &[this]);
    let hint = add(
        card,
        "UILabel",
        Rect::new(MARGIN * 1.5, BAR + 6.0, card_width - MARGIN * 3.0, 24.0),
    );
    runtime::send(hint, "setTextColor:", &[color("placeholderTextColor")]);
    property_set_object(this, "textView", text);
    property_set_object(this, "hintLabel", hint);
    property_set_object(this, "postButton", post);
    property_set_object(this, "card", card);
    reload_items(this, 0);
    validate(this, 0);
}

extern "C" fn view_did_appear(this: Id, _: Sel, _animated: bool) {
    runtime::send(this, "presentationAnimationDidFinish", &[]);
    runtime::send(this, "validateContent", &[]);
}

extern "C" fn text_view(this: Id, _: Sel) -> Id {
    kept(this, "textView")
}

extern "C" fn content_text(this: Id, _: Sel) -> Id {
    match kept(this, "textView") {
        0 => string::hand_out(""),
        text => runtime::send(text, "text", &[]),
    }
}

extern "C" fn placeholder(this: Id, _: Sel) -> Id {
    kept(this, "placeholder")
}

extern "C" fn set_placeholder(this: Id, _: Sel, text: Id) {
    property_set_object(this, "placeholder", text);
    show_hint(this);
}

/// The placeholder shows while the text is empty.
fn show_hint(this: Id) {
    let hint = kept(this, "hintLabel");
    if hint == 0 {
        return;
    }
    let empty = match content_text(this, 0) {
        0 => true,
        text => string::get(text).is_empty(),
    };
    let shown = if empty { kept(this, "placeholder") } else { 0 };
    let shown = if shown == 0 { string::hand_out("") } else { shown };
    runtime::send(hint, "setText:", &[shown]);
}

extern "C" fn remaining(this: Id, _: Sel) -> Id {
    kept(this, "charactersRemaining")
}

extern "C" fn set_remaining(this: Id, _: Sel, number: Id) {
    property_set_object(this, "charactersRemaining", number);
    let title = match number {
        0 => "Post".to_string(),
        number => format!("Post {}", runtime::send(number, "integerValue", &[]) as isize),
    };
    let post = kept(this, "postButton");
    if post != 0 {
        runtime::send(post, "setTitle:forState:", &[string::hand_out(&title), 0]);
    }
}

extern "C" fn completion_controller(this: Id, _: Sel) -> Id {
    kept(this, "autoCompletion")
}

extern "C" fn set_completion_controller(this: Id, _: Sel, controller: Id) {
    property_set_object(this, "autoCompletion", controller);
}

extern "C" fn is_valid(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn validate(this: Id, _: Sel) {
    let valid = runtime::send(this, "isContentValid", &[]) & 0xFF != 0;
    let post = kept(this, "postButton");
    if post != 0 {
        runtime::send(post, "setEnabled:", &[usize::from(valid)]);
    }
}

extern "C" fn text_changed(this: Id, _: Sel, _text: Id) {
    show_hint(this);
    runtime::send(this, "validateContent", &[]);
}

extern "C" fn nothing(_this: Id, _: Sel) {}

extern "C" fn configuration_items(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

/// The rows under the text, one for each configuration item.
extern "C" fn reload_items(this: Id, _: Sel) {
    let card = kept(this, "card");
    if card == 0 {
        return;
    }
    let old = kept(this, "rows");
    if old != 0 {
        for row in collections::array_items(old) {
            runtime::send(row, "removeFromSuperview", &[]);
        }
    }
    let items = match runtime::send(this, "configurationItems", &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    property_set_object(this, "items", collections::array_autoreleased(&items));
    let (width, _, _) = views::reported_screen_points();
    let card_width = (width - MARGIN * 2.0).min(CARD_WIDTH);
    let mut rows = Vec::new();
    for (index, &item) in items.iter().enumerate() {
        let text = |message: &str| match runtime::send(item, message, &[]) {
            0 => String::new(),
            text => string::get(text),
        };
        let line = format!("{}   {}", text("title"), text("value"));
        let top = BAR + TEXT_HEIGHT + index as f64 * BAR;
        let frame = Rect::new(0.0, top, card_width, BAR);
        let row = button(this, card, frame, &line, "gamebridgeRow:");
        runtime::send(row, "setTag:", &[index]);
        rows.push(row);
    }
    property_set_object(this, "rows", collections::array_autoreleased(&rows));
    let height = BAR + TEXT_HEIGHT + items.len() as f64 * BAR;
    let frame = Rect::new((width - card_width) * 0.5, CARD_TOP, card_width, height);
    send_struct(card, "setFrame:", frame);
}

extern "C" fn row_tapped(this: Id, _: Sel, row: Id) {
    let index = runtime::send(row, "tag", &[]);
    let items = collections::array_items(kept(this, "items"));
    let Some(&item) = items.get(index) else {
        return;
    };
    let handler = runtime::send(item, "tapHandler", &[]);
    if handler != 0 {
        call_block_later(handler, [0, 0, 0]);
    }
}

extern "C" fn push(this: Id, _: Sel, controller: Id) {
    property_set(this, "pushed", 1);
    runtime::send(this, "presentViewController:animated:completion:", &[controller, 1, 0]);
}

extern "C" fn pop(this: Id, _: Sel) {
    if property_get(this, "pushed").unwrap_or(0) != 0 {
        property_set(this, "pushed", 0);
        runtime::send(this, "dismissViewControllerAnimated:completion:", &[1, 0]);
        reload_items(this, 0);
    }
}

extern "C" fn post_tapped(this: Id, _: Sel) {
    runtime::send(this, "didSelectPost", &[]);
}

extern "C" fn did_select_post(this: Id, _: Sel) {
    let context = runtime::send(this, "extensionContext", &[]);
    let none = collections::array_autoreleased(&[]);
    runtime::send(context, "completeRequestReturningItems:completionHandler:", &[none, 0]);
}

extern "C" fn did_select_cancel(this: Id, _: Sel) {
    let context = runtime::send(this, "extensionContext", &[]);
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out("NSCocoaErrorDomain"), CANCELLED, 0],
    );
    runtime::send(context, "cancelRequestWithError:", &[error]);
}

extern "C" fn cancel(this: Id, _: Sel) {
    runtime::send(this, "didSelectCancel", &[]);
}
