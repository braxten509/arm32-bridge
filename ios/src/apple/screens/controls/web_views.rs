//! `UIWebView` and `WKWebView`: their settings, and a page shown as plain text where there is no viewer.
//!
//! Used by `super::register` during UIKit control setup, and by `super::web_loading`, which
//! loads the pages and tells the game how that goes.
//!
//! Uses `super::{helpers, web_loading, browser_names}`, `core_data::string`,
//! `graphics::geometry`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, property accessors, showing a page as text, and
//! `UIWebView` load/scroll-view methods.

use super::browser_names;
use super::helpers::{frame_of, get_id, new_view_named, set_frame, super_init_frame, text_of, view_class};
use super::web_loading;
use super::web_view_pages::{self, Change, BACK_FORWARD, RELOAD};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::web_pages::{self, Given};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{
    define_property, property_set, property_set_copy, property_set_new, property_set_object,
};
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
            ("canGoBack", can_go_back as usize),
            ("canGoForward", can_go_forward as usize),
            ("goBack", go_back as usize),
            ("goForward", go_forward as usize),
            ("reload", reload as usize),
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
    web_pages::register_touches(web);
    let wk_web = view_class("WKWebView", "UIView");
    methods(
        wk_web,
        &[
            ("initWithFrame:", web_view_init_with_frame as usize),
            ("initWithFrame:configuration:", wk_init_with_configuration as usize),
            ("scrollView", web_scroll_view as usize),
        ],
    );
    web_pages::register_touches(wk_web);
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
pub fn show_page(view: Id, html: &str) {
    property_set_new(view, "lastHtml", string::make(html));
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
        property_set_copy(this, "webConfiguration", configuration, copy);
    }
    this
}

extern "C" fn web_load_html(this: Id, _: Sel, html: Id, base: Id) {
    let given = Given::own("text/html", "utf-8", text_of(html).into_bytes());
    web_loading::load_own(this, given, base);
}

extern "C" fn web_load_data(this: Id, _: Sel, payload: Id, kind: Id, encoding: Id, base: Id) {
    let given = Given::own(&text_of(kind), &text_of(encoding), web_pages::bytes_of(payload));
    web_loading::load_own(this, given, base);
}

// ----- The pages before and after -----

extern "C" fn can_go_back(this: Id, _: Sel) -> bool {
    web_view_pages::neighbor(this, -1).is_some()
}

extern "C" fn can_go_forward(this: Id, _: Sel) -> bool {
    web_view_pages::neighbor(this, 1).is_some()
}

/// Shows the page `steps` from this one again, if there is one.
fn go(view: Id, steps: isize, kind: usize) {
    if let Some((page, place)) = web_view_pages::neighbor(view, steps) {
        web_loading::load(view, page.request, page.own, kind, Change::To(place));
    }
}

extern "C" fn go_back(this: Id, _: Sel) {
    go(this, -1, BACK_FORWARD);
}

extern "C" fn go_forward(this: Id, _: Sel) {
    go(this, 1, BACK_FORWARD);
}

extern "C" fn reload(this: Id, _: Sel) {
    go(this, 0, RELOAD);
}

extern "C" fn web_scroll_view(this: Id, _: Sel) -> Id {
    web_pages::scroll_view(this)
}

extern "C" fn run_script(this: Id, _: Sel, script: Id) -> Id {
    if let Some(answer) = browser_names::script_answer(this, script) {
        return answer;
    }
    if web_pages::is_open(this) {
        return string::hand_out(&web_view_pages::script_text(this, &text_of(script)));
    }
    string::make("")
}
