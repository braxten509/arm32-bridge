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

use super::helpers::{
    frame_of, get_id, later, mark_not_drawn, new_view_named, super_init_frame, tell, text_of, view_class,
};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const NAVIGATION_TYPE_OTHER: usize = 5;
const URL_ERROR_NOT_CONNECTED: isize = -1009;
const URL_ERROR_RESOURCE_UNAVAILABLE: isize = -1008;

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
            (
                "stringByEvaluatingJavaScriptFromString:",
                empty_string_with_object as usize,
            ),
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
            ("setDataDetectorTypes:", stubs::ignore_integer as usize),
            ("setAllowsInlineMediaPlayback:", stubs::ignore_bool as usize),
            ("setMediaPlaybackRequiresUserAction:", stubs::ignore_bool as usize),
            ("setSuppressesIncrementalRendering:", stubs::ignore_bool as usize),
            ("setKeyboardDisplayRequiresUserAction:", stubs::ignore_bool as usize),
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
            ("URL", wk_current_url as usize),
            ("isLoading", stubs::return_false as usize),
            ("stopLoading", stubs::return_nothing as usize),
        ],
    );
    let _ = crate::apple::shared::object::define_class("WKWebViewConfiguration", "NSObject", 8);
}

define_property!(web_delegate, web_set_delegate, "delegate", assign, 0);
define_property!(web_request, web_set_request_unused, "request", id, 0);
define_property!(web_scales, web_set_scales, "scalesPageToFit", bool, false);

extern "C" fn web_view_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    mark_not_drawn(this);
    this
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
    property_set(this, "request", request as u64);
    let url = runtime::send(request, "URL", &[]);
    let address = text_of(runtime::send(url, "absoluteString", &[]));
    if gamebridge_offline::is_global_active() && (address.starts_with("http://") || address.starts_with("https://")) {
        if let Some((_, response)) = crate::apple::media::web::fetch_request_object(request) {
            let body = String::from_utf8_lossy(&response.materialized_body()).into_owned();
            property_set(this, "lastHtml", string::make(&body) as u64);
            later(move || {
                let delegate = get_id(this, "delegate");
                if let Some(answer) = tell(
                    delegate,
                    "webView:shouldStartLoadWithRequest:navigationType:",
                    &[this, request, NAVIGATION_TYPE_OTHER],
                ) {
                    if answer & 0xFF == 0 {
                        return;
                    }
                }
                tell(delegate, "webViewDidStartLoad:", &[this]);
                tell(delegate, "webViewDidFinishLoad:", &[this]);
            });
            return;
        }
    }
    web_fail(this, request, address);
}

extern "C" fn wk_init_with_configuration(this: Id, _: Sel, frame: Rect, _configuration: Id) -> Id {
    super_init_frame(this, "UIView", frame);
    mark_not_drawn(this);
    this
}

extern "C" fn wk_load_request(this: Id, _: Sel, request: Id) -> Id {
    property_set(this, "request", request as u64);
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

extern "C" fn web_load_html(this: Id, _: Sel, _html: Id, _base: Id) {
    web_fail(this, 0, "(text given by the game)".into());
}

extern "C" fn web_load_data(this: Id, _: Sel, _data: Id, _mime: Id, _encoding: Id, _base: Id) {
    web_fail(this, 0, "(data given by the game)".into());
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

extern "C" fn empty_string_with_object(_this: Id, _: Sel, _value: Id) -> Id {
    string::make("")
}
