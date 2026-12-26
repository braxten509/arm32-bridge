//! `WKWebView` calls beyond plain loading: scripts, files, history, and its smaller settings.
//!
//! No web engine runs here. A script, but for the browser name's, is answered with the error WebKit
//! gives when it can't run one, so the app takes its own way out instead of waiting for an answer.
//!
//! Used by `super::register`. Uses `super::web_views` through its methods, `super::helpers`
//! (`later`), `crate::apple::{core_data::string, services::extras}`,
//! `crate::apple::shared::{object, stored_settings, stubs}`, `crate::apple_objects::runtime` and
//! `crate::apple_system::mach` blocks.
//!
//! Main parts, in order: `register`, scripts, loading, and scheme handlers.

use super::browser_names;
use super::helpers::later;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `WKErrorWebViewInvalidated`.
const VIEW_INVALIDATED: isize = 3;
const SCHEME_HANDLERS: &str = "schemeHandlers";
/// The schemes WebKit keeps for itself.
const OWN_SCHEMES: [&str; 9] = ["http", "https", "file", "ftp", "about", "data", "blob", "ws", "wss"];

/// Adds the methods to `WKWebView`, `WKWebViewConfiguration` and `WKPreferences`.
pub(super) fn register() {
    let web = runtime::class_named("WKWebView");
    class_methods(web, &[("handlesURLScheme:", handles_scheme as usize)]);
    methods(
        web,
        &[
            ("evaluateJavaScript:completionHandler:", evaluate as usize),
            (
                "evaluateJavaScript:inFrame:inContentWorld:completionHandler:",
                evaluate_in_frame as usize,
            ),
            (
                "callAsyncJavaScript:arguments:inFrame:inContentWorld:completionHandler:",
                call_async as usize,
            ),
            ("loadFileURL:allowingReadAccessToURL:", load_file as usize),
            ("loadHTMLString:baseURL:", load_text as usize),
            ("loadData:MIMEType:characterEncodingName:baseURL:", load_data as usize),
            ("reload", stubs::return_nil as usize),
            ("reloadFromOrigin", stubs::return_nil as usize),
            ("goBack", stubs::return_nil as usize),
            ("goForward", stubs::return_nil as usize),
            ("canGoBack", stubs::return_false as usize),
            ("canGoForward", stubs::return_false as usize),
            ("hasOnlySecureContent", stubs::return_false as usize),
            ("estimatedProgress", progress as usize),
        ],
    );
    stored_settings(
        web,
        &[
            ("UIDelegate", Setting::Weak),
            ("title", Setting::Copied),
            ("allowsLinkPreview", Setting::Flag(true)),
            ("allowsBackForwardNavigationGestures", Setting::Flag(false)),
            ("isInspectable", Setting::Flag(false)),
            ("inspectable", Setting::Flag(false)),
        ],
    );
    let configuration = runtime::class_named("WKWebViewConfiguration");
    methods(
        configuration,
        &[
            ("setURLSchemeHandler:forURLScheme:", set_scheme_handler as usize),
            ("urlSchemeHandlerForURLScheme:", scheme_handler as usize),
        ],
    );
    stored_settings(
        configuration,
        &[
            ("requiresUserActionForMediaPlayback", Setting::Flag(true)),
            ("limitsNavigationsToAppBoundDomains", Setting::Flag(false)),
            ("upgradeKnownHostsToHTTPS", Setting::Flag(true)),
        ],
    );
    let preferences = runtime::class_named("WKPreferences");
    if preferences != 0 {
        stored_settings(preferences, &[("inactiveSchedulingPolicy", Setting::Integer(0))]);
    }
}

// ----- Scripts -----

extern "C" fn evaluate(this: Id, _: Sel, script: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let known = browser_names::script_answer(this, script);
    let known = known.map(counted::retain);
    let block = block_copy(handler as *mut BlockHeader) as usize;
    later(move || {
        let error = match known {
            Some(_) => 0,
            None => extras::error("WKErrorDomain", VIEW_INVALIDATED, "The web view can’t run scripts."),
        };
        let header = block as *const BlockHeader;
        let answer: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        answer(block, known.unwrap_or(0), error);
        if let Some(value) = known {
            counted::release(value);
        }
        block_release(block as *mut BlockHeader);
    });
}

extern "C" fn evaluate_in_frame(this: Id, selector: Sel, script: Id, _frame: Id, _world: Id, handler: usize) {
    evaluate(this, selector, script, handler);
}

extern "C" fn call_async(this: Id, selector: Sel, script: Id, _arguments: Id, _frame: Id, _world: Id, handler: usize) {
    evaluate(this, selector, script, handler);
}

// ----- Loading -----

/// All loads end the way a plain request does; the address is what the view then reports.
fn load(web: Id, address: Id) -> Id {
    let address = match address {
        0 => {
            let blank = string::make("about:blank");
            runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[blank])
        }
        address => address,
    };
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[address]);
    runtime::send(web, "loadRequest:", &[request])
}

extern "C" fn load_file(this: Id, _: Sel, address: Id, _folder: Id) -> Id {
    load(this, address)
}

extern "C" fn load_text(this: Id, _: Sel, _text: Id, base: Id) -> Id {
    load(this, base)
}

extern "C" fn load_data(this: Id, _: Sel, _data: Id, _kind: Id, _encoding: Id, base: Id) -> Id {
    load(this, base)
}

extern "C" fn progress(_this: Id, _: Sel) -> f64 {
    1.0
}

// ----- Scheme handlers -----

extern "C" fn handles_scheme(_: Class, _: Sel, scheme: Id) -> bool {
    let scheme = string::get(scheme).to_ascii_lowercase();
    OWN_SCHEMES.contains(&scheme.as_str())
}

fn scheme_key(scheme: Id) -> Id {
    string::make(&string::get(scheme).to_ascii_lowercase())
}

extern "C" fn set_scheme_handler(this: Id, _: Sel, handler: Id, scheme: Id) {
    let known = property_get(this, SCHEME_HANDLERS).unwrap_or(0) as Id;
    let mut pairs = match known {
        0 => Vec::new(),
        _ => collections::dictionary_pairs(known),
    };
    let wanted = scheme_key(scheme);
    pairs.retain(|&(known, _)| string::get(known) != string::get(wanted));
    if handler != 0 {
        pairs.push((wanted, handler));
    }
    property_set_object(this, SCHEME_HANDLERS, collections::dictionary_from(&pairs));
}

extern "C" fn scheme_handler(this: Id, _: Sel, scheme: Id) -> Id {
    match property_get(this, SCHEME_HANDLERS) {
        Some(known) if known != 0 => collections::dictionary_get(known as Id, scheme_key(scheme)),
        _ => 0,
    }
}
