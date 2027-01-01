//! The small objects WebKit hands to delegates: navigations, frames, origins and configurations.
//!
//! Used by `super` and its loading, script and export parts. Uses `crate::apple::shared::described`.
//!
//! Main parts, in order: the table, `register`, and makers for frames and origins.

use crate::apple::core_data::string;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use gamebridge_offline::http::{effective_port, split_url};

const CLASSES: &[Described] = &[
    Described {
        name: "WKNavigation",
        properties: &[("effectiveContentMode", Whole(0))],
        ..BARE
    },
    Described {
        name: "WKNavigationAction",
        properties: &[
            ("sourceFrame", Strong),
            ("targetFrame", Strong),
            ("navigationType", Whole(-1)),
            ("request", Copied),
            ("shouldPerformDownload", Flag(false)),
            ("isContentRuleListRedirect", Flag(false)),
            ("buttonNumber", Whole(0)),
            ("modifierFlags", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "WKNavigationResponse",
        properties: &[
            ("forMainFrame", Flag(true)),
            ("response", Strong),
            ("canShowMIMEType", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "WKFrameInfo",
        properties: &[
            ("mainFrame", Flag(true)),
            ("request", Copied),
            ("securityOrigin", Strong),
            ("webView", Weak),
        ],
        ..BARE
    },
    Described {
        name: "WKSecurityOrigin",
        properties: &[("protocol", Copied), ("host", Copied), ("port", Whole(0))],
        ..BARE
    },
    Described {
        name: "WKWindowFeatures",
        properties: &[
            ("menuBarVisibility", Strong),
            ("statusBarVisibility", Strong),
            ("toolbarsVisibility", Strong),
            ("allowsResizing", Strong),
            ("x", Strong),
            ("y", Strong),
            ("width", Strong),
            ("height", Strong),
        ],
        ..BARE
    },
    Described {
        name: "WKOpenPanelParameters",
        properties: &[
            ("allowsMultipleSelection", Flag(false)),
            ("allowsDirectories", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "WKContextMenuElementInfo",
        properties: &[("linkURL", Copied)],
        ..BARE
    },
    Described {
        name: "WKPreviewElementInfo",
        properties: &[("linkURL", Copied)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
}

/// The origin of an address: its scheme, host and port (0 for the scheme's usual one).
pub(super) fn origin_of(address: &str) -> Id {
    let origin = super::autoreleased("WKSecurityOrigin");
    let (scheme, host, port) = match split_url(address) {
        Some((scheme, host, port, _)) => {
            let usual = effective_port(&scheme, -1);
            let port = effective_port(&scheme, port);
            (scheme, host, if port == usual { 0 } else { port })
        }
        None => (address.split(':').next().unwrap_or("").to_string(), String::new(), 0i32),
    };
    property_set_object(origin, "protocol", super::text(&scheme.to_ascii_lowercase()));
    property_set_object(origin, "host", super::text(&host.to_ascii_lowercase()));
    property_set(origin, "port", port.max(0) as u64);
    origin
}

/// The main frame of a web view showing `request`.
pub(super) fn main_frame(view: Id, request: Id) -> Id {
    frame_info(view, request, true, "main", "")
}

/// Builds a `WKFrameInfo` for either the main frame or a specific subframe.
pub(super) fn frame_info(view: Id, request: Id, is_main_frame: bool, frame_key: &str, origin_override: &str) -> Id {
    let frame = super::autoreleased("WKFrameInfo");
    property_set(frame, "mainFrame", u64::from(is_main_frame));
    property_set_object(frame, "request", request);
    let url = match request {
        0 => 0,
        request => runtime::send(request, "URL", &[]),
    };
    let address = match url {
        0 => "about:blank".to_string(),
        url => string::get(runtime::send(url, "absoluteString", &[])),
    };
    let origin_source = if !origin_override.is_empty() && origin_override != "null" {
        origin_override
    } else {
        &address
    };
    property_set_object(frame, "securityOrigin", origin_of(origin_source));
    property_set(frame, "webView", view as u64);
    let key = if frame_key.is_empty() { "main" } else { frame_key };
    property_set_object(frame, "frameKey", super::text(key));
    frame
}

/// The internal Android frame key recorded on a `WKFrameInfo`, defaulting to `"main"`.
pub(super) fn frame_key_of(frame: Id) -> String {
    if frame == 0 {
        return "main".to_string();
    }
    let key_object = property_get(frame, "frameKey").unwrap_or(0) as Id;
    if key_object != 0 {
        let key = string::get(key_object);
        if !key.is_empty() {
            return key;
        }
    }
    "main".to_string()
}
