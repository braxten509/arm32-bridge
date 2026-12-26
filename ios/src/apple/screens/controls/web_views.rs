//! `UIWebView` and `WKWebView`: their settings, and a page shown as plain text.
//!
//! Used by `super::register` during UIKit control setup, and by `super::web_loading`, which
//! loads the pages and tells the game how that goes.
//!
//! Uses `super::{helpers, web_loading, browser_names}`, `core_data::string`,
//! `graphics::geometry`, `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, property accessors, showing a page as text, and
//! `UIWebView` load/scroll-view methods.

use super::browser_names;
use super::helpers::{frame_of, get_id, new_view_named, set_frame, super_init_frame, text_of, view_class};
use super::web_loading;
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const WEB_TEXT_PADDING: f64 = 12.0;

/// Registers the `UIWebView` class and its loading, navigation, and configuration methods.
pub(super) fn register() {
    let web = view_class("UIWebView", "UIView");
    methods(
        web,
        &[
            ("initWithFrame:", web_view_init_with_frame as usize),
            ("delegate", web_delegate as usize),
            ("setDelegate:", web_set_delegate as usize),
            ("request", web_request as usize),
            ("loadHTMLString:baseURL:", web_load_html as usize),
            ("loadData:MIMEType:textEncodingName:baseURL:", web_load_data as usize),
            ("stringByEvaluatingJavaScriptFromString:", run_script as usize),
            ("scalesPageToFit", web_scales as usize),
            ("setScalesPageToFit:", web_set_scales as usize),
            ("scrollView", web_scroll_view as usize),
            ("canGoBack", stubs::return_false as usize),
            ("canGoForward", stubs::return_false as usize),
            ("goBack", stubs::return_nothing as usize),
            ("goForward", stubs::return_nothing as usize),
            ("reload", stubs::return_nothing as usize),
            ("dataDetectorTypes", web_data_detectors as usize),
            ("setDataDetectorTypes:", web_set_data_detectors as usize),
            ("detectsPhoneNumbers", web_detects_phone as usize),
            ("setDetectsPhoneNumbers:", web_set_detects_phone as usize),
            ("allowsInlineMediaPlayback", web_inline_media as usize),
            ("setAllowsInlineMediaPlayback:", web_set_inline_media as usize),
            ("mediaPlaybackRequiresUserAction", web_media_user_action as usize),
            (
                "setMediaPlaybackRequiresUserAction:",
                web_set_media_user_action as usize,
            ),
            ("mediaPlaybackAllowsAirPlay", web_media_airplay as usize),
            ("setMediaPlaybackAllowsAirPlay:", web_set_media_airplay as usize),
            ("suppressesIncrementalRendering", web_suppress_incremental as usize),
            (
                "setSuppressesIncrementalRendering:",
                web_set_suppress_incremental as usize,
            ),
            ("keyboardDisplayRequiresUserAction", web_keyboard_user_action as usize),
            (
                "setKeyboardDisplayRequiresUserAction:",
                web_set_keyboard_user_action as usize,
            ),
        ],
    );
    let _ = web_set_request_unused;
    let wk_web = view_class("WKWebView", "UIView");
    methods(
        wk_web,
        &[
            ("initWithFrame:", web_view_init_with_frame as usize),
            ("initWithFrame:configuration:", wk_init_with_configuration as usize),
            ("navigationDelegate", web_delegate as usize),
            ("setNavigationDelegate:", web_set_delegate as usize),
            ("scrollView", web_scroll_view as usize),
        ],
    );
    crate::apple::shared::object::define_class("WKWebViewConfiguration", "NSObject", 8);
}

define_property!(web_delegate, web_set_delegate, "delegate", assign, 0);
define_property!(web_request, web_set_request_unused, "request", id, 0);
define_property!(web_scales, web_set_scales, "scalesPageToFit", bool, false);
define_property!(
    web_data_detectors,
    web_set_data_detectors,
    "dataDetectorTypes",
    isize,
    0
);
define_property!(
    web_detects_phone,
    web_set_detects_phone,
    "detectsPhoneNumbers",
    bool,
    true
);
define_property!(
    web_inline_media,
    web_set_inline_media,
    "allowsInlineMediaPlayback",
    bool,
    false
);
define_property!(
    web_media_user_action,
    web_set_media_user_action,
    "mediaPlaybackRequiresUserAction",
    bool,
    true
);
define_property!(
    web_media_airplay,
    web_set_media_airplay,
    "mediaPlaybackAllowsAirPlay",
    bool,
    true
);
define_property!(
    web_suppress_incremental,
    web_set_suppress_incremental,
    "suppressesIncrementalRendering",
    bool,
    false
);
define_property!(
    web_keyboard_user_action,
    web_set_keyboard_user_action,
    "keyboardDisplayRequiresUserAction",
    bool,
    true
);

extern "C" fn web_view_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    this
}

/// Strips basic HTML tags and decodes common entities into readable offline text.
fn html_to_plain_text(html: &str) -> String {
    let mut output = String::with_capacity(html.len());
    let mut in_tag = false;
    let mut tag_name = String::new();
    let mut skip_body = false;
    for character in html.chars() {
        if character == '<' {
            in_tag = true;
            tag_name.clear();
            continue;
        }
        if in_tag {
            if character == '>' {
                in_tag = false;
                let lower = tag_name.trim().to_ascii_lowercase();
                if lower.starts_with("script") || lower.starts_with("style") {
                    skip_body = true;
                } else if lower.starts_with("/script") || lower.starts_with("/style") {
                    skip_body = false;
                } else if matches!(
                    lower.split_whitespace().next().unwrap_or(""),
                    "br" | "br/" | "/p" | "/div" | "/li" | "/h1" | "/h2" | "/h3" | "/tr"
                ) && !output.ends_with('\n')
                {
                    output.push('\n');
                }
            } else {
                tag_name.push(character);
            }
            continue;
        }
        if !skip_body {
            output.push(character);
        }
    }
    output
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_string()
}

/// Shows a page as plain text.
pub(super) fn show_page(view: Id, html: &str) {
    property_set_object(view, "lastHtml", string::make(html));
    let plain = html_to_plain_text(html);
    let bounds = frame_of(view).size;
    let label_frame = Rect::new(
        WEB_TEXT_PADDING,
        WEB_TEXT_PADDING,
        (bounds.width - WEB_TEXT_PADDING * 2.0).max(1.0),
        (bounds.height - WEB_TEXT_PADDING * 2.0).max(1.0),
    );
    let label = match get_id(view, "contentLabel") {
        0 => {
            let created = new_view_named("UILabel", label_frame);
            property_set(created, "numberOfLines", 0);
            property_set_object(view, "contentLabel", created);
            runtime::send(view, "addSubview:", &[created]);
            created
        }
        existing => {
            set_frame(existing, label_frame);
            existing
        }
    };
    runtime::send(label, "setText:", &[string::make(&plain)]);
}

/// Keeps a copy of the configuration, as WebKit does, for `-configuration`.
extern "C" fn wk_init_with_configuration(this: Id, _: Sel, frame: Rect, configuration: Id) -> Id {
    super_init_frame(this, "UIView", frame);
    if configuration != 0 {
        let copy = runtime::send(configuration, "copyWithZone:", &[0]);
        property_set_object(this, "webConfiguration", copy);
    }
    this
}

extern "C" fn web_load_html(this: Id, _: Sel, html: Id, _base: Id) {
    web_loading::load_text(this, &text_of(html));
}

extern "C" fn web_load_data(this: Id, _: Sel, payload: Id, _mime: Id, _encoding: Id, _base: Id) {
    let bytes = if payload == 0 { Vec::new() } else { data::bytes(payload) };
    web_loading::load_text(this, &String::from_utf8_lossy(&bytes));
}

extern "C" fn web_scroll_view(this: Id, _: Sel) -> Id {
    if let Some(view) = property_get(this, "scrollView") {
        return view as Id;
    }
    let view = new_view_named(
        "UIScrollView",
        Rect {
            origin: Point::default(),
            size: frame_of(this).size,
        },
    );
    property_set(this, "scrollView", view as u64);
    view
}

extern "C" fn run_script(this: Id, _: Sel, script: Id) -> Id {
    browser_names::script_answer(this, script).unwrap_or_else(|| string::make(""))
}
