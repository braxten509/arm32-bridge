//! `UIWebView` offline stand-in reporting load failure through `UIWebViewDelegate`.
//!
//! Used by `super::register` during UIKit control setup so games opening an in-app web page
//! receive standard offline/unavailable error callbacks instead of hanging forever.
//!
//! Uses `super::helpers`, `core_data::string`, `graphics::geometry`, `services::extras`,
//! `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: navigation/error constants, `register`, property accessors, and
//! `UIWebView` load/scroll-view methods.

use super::browser_names;
use super::helpers::{frame_of, get_id, later, new_view_named, set_frame, super_init_frame, tell, text_of, view_class};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const NAVIGATION_TYPE_OTHER: usize = 5;
const URL_ERROR_NOT_CONNECTED: isize = -1009;
const URL_ERROR_RESOURCE_UNAVAILABLE: isize = -1008;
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
            ("loadRequest:", web_load_request as usize),
            ("loadHTMLString:baseURL:", web_load_html as usize),
            ("loadData:MIMEType:textEncodingName:baseURL:", web_load_data as usize),
            ("stringByEvaluatingJavaScriptFromString:", run_script as usize),
            ("scalesPageToFit", web_scales as usize),
            ("setScalesPageToFit:", web_set_scales as usize),
            ("scrollView", web_scroll_view as usize),
            ("isLoading", stubs::return_false as usize),
            ("canGoBack", stubs::return_false as usize),
            ("canGoForward", stubs::return_false as usize),
            ("goBack", stubs::return_nothing as usize),
            ("goForward", stubs::return_nothing as usize),
            ("reload", stubs::return_nothing as usize),
            ("stopLoading", stubs::return_nothing as usize),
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
            ("loadRequest:", wk_load_request as usize),
            ("scrollView", web_scroll_view as usize),
            ("URL", wk_current_url as usize),
            ("isLoading", stubs::return_false as usize),
            ("stopLoading", stubs::return_nothing as usize),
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

fn show_local_html(view: Id, request: Id, html: String) {
    property_set_object(view, "lastHtml", string::make(&html));
    let plain = html_to_plain_text(&html);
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
    later(move || {
        let delegate = get_id(view, "delegate");
        if request != 0 {
            if let Some(answer) = tell(
                delegate,
                "webView:shouldStartLoadWithRequest:navigationType:",
                &[view, request, NAVIGATION_TYPE_OTHER],
            ) {
                if answer & 0xFF == 0 {
                    return;
                }
            }
        }
        tell(delegate, "webViewDidStartLoad:", &[view]);
        tell(delegate, "webViewDidFinishLoad:", &[view]);
    });
}

/// Posts start-load and offline/unavailable failure delegate callbacks for `view`.
fn web_fail(view: Id, request: Id, address: String) {
    let network = address.starts_with("http:") || address.starts_with("https:");
    later(move || {
        let delegate = get_id(view, "delegate");
        if request != 0 {
            if let Some(answer) = tell(
                delegate,
                "webView:shouldStartLoadWithRequest:navigationType:",
                &[view, request, NAVIGATION_TYPE_OTHER],
            ) {
                if answer & 0xFF == 0 {
                    return;
                }
            }
        }
        crate::log!("web view {view:#x}: page \"{address}\" can't be shown here; telling the game it failed to load");
        tell(delegate, "webViewDidStartLoad:", &[view]);
        let error = if network {
            extras::error(
                "NSURLErrorDomain",
                URL_ERROR_NOT_CONNECTED,
                "The Internet connection appears to be offline.",
            )
        } else {
            extras::error(
                "NSURLErrorDomain",
                URL_ERROR_RESOURCE_UNAVAILABLE,
                "The requested resource is unavailable.",
            )
        };
        tell(delegate, "webView:didFailLoadWithError:", &[view, error]);
    });
}

extern "C" fn web_load_request(this: Id, _: Sel, request: Id) {
    property_set_held(this, "request", request);
    let url = runtime::send(request, "URL", &[]);
    let address = text_of(runtime::send(url, "absoluteString", &[]));
    if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        let path = text_of(runtime::send(url, "path", &[]));
        if let Ok(bytes) = std::fs::read(&path) {
            show_local_html(this, request, String::from_utf8_lossy(&bytes).into_owned());
            return;
        }
    }
    if gamebridge_offline::is_global_active() && (address.starts_with("http://") || address.starts_with("https://")) {
        if let Some((_, response)) = crate::apple::media::web::fetch_request_object(request) {
            let body = String::from_utf8_lossy(&response.unpacked_body()).into_owned();
            show_local_html(this, request, body);
            return;
        }
    }
    web_fail(this, request, address);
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

extern "C" fn wk_load_request(this: Id, _: Sel, request: Id) -> Id {
    property_set_held(this, "request", request);
    let url = runtime::send(request, "URL", &[]);
    let address = text_of(runtime::send(url, "absoluteString", &[]));
    let fetched = gamebridge_offline::is_global_active()
        && (address.starts_with("http://") || address.starts_with("https://"))
        && crate::apple::media::web::fetch_request_object(request).is_some();
    later(move || {
        let delegate = get_id(this, "delegate");
        if fetched {
            tell(delegate, "webView:didCommitNavigation:", &[this, 0]);
            tell(delegate, "webView:didFinishNavigation:", &[this, 0]);
        } else {
            let error = extras::error(
                "NSURLErrorDomain",
                URL_ERROR_NOT_CONNECTED,
                "The Internet connection appears to be offline.",
            );
            tell(
                delegate,
                "webView:didFailProvisionalNavigation:withError:",
                &[this, 0, error],
            );
        }
    });
    0
}

extern "C" fn wk_current_url(this: Id, _: Sel) -> Id {
    let request = get_id(this, "request");
    if request == 0 {
        0
    } else {
        runtime::send(request, "URL", &[])
    }
}

extern "C" fn web_load_html(this: Id, _: Sel, html: Id, _base: Id) {
    show_local_html(this, 0, text_of(html));
}

extern "C" fn web_load_data(this: Id, _: Sel, payload: Id, _mime: Id, _encoding: Id, _base: Id) {
    let bytes = if payload == 0 { Vec::new() } else { data::bytes(payload) };
    show_local_html(this, 0, String::from_utf8_lossy(&bytes).into_owned());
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
