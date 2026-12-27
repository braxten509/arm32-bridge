//! Remaining WebKit classes, methods, and symbols added in recent iOS releases.
//!
//! Used by `super::register`. Defines `WKContentWorldConfiguration`, `WKDOMNodeSnapshot`,
//! `WKFormInfo`, and `WKJSHandle`, extends `NSAttributedString` and `WK*` classes with modern
//! methods, and exports `WKWebsiteDataTypeScreenTime`.
//!
//! Uses `super::{answer_later, text}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::screens::controls::Insets`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `Described` tables, `register`, and custom async/HTML/web-view methods.

use super::answer_later;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls::Insets;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Itself, Make, Nothing, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const CLASSES: &[Described] = &[
    Described {
        name: "WKContentWorldConfiguration",
        properties: &[
            ("allowAccessingClosedShadowRoots", Flag(false)),
            ("autofillScriptingEnabled", Flag(false)),
            ("elementUserInfoEnabled", Flag(false)),
            ("jsHandleCreationEnabled", Flag(false)),
            ("legacyBuiltinOverridesEnabled", Flag(false)),
            ("nodeSnapshotCreationEnabled", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "WKDOMNodeSnapshot",
        properties: &[("nodeName", Copied)],
        ..BARE
    },
    Described {
        name: "WKFormInfo",
        properties: &[
            ("formValues", Copied),
            ("httpMethod", Copied),
            ("submissionURL", Strong),
        ],
        ..BARE
    },
    Described {
        name: "WKJSHandle",
        properties: &[("world", Strong)],
        ..BARE
    },
];

const EXTENSIONS: &[Described] = &[
    Described {
        name: "WKContentWorld",
        of_class: &[("worldWithConfiguration:", Shared)],
        ..BARE
    },
    Described {
        name: "WKFrameInfo",
        properties: &[("mainFrame", Flag(true))],
        ..BARE
    },
    Described {
        name: "WKNavigationAction",
        properties: &[("mainFrameNavigation", Strong)],
        ..BARE
    },
    Described {
        name: "WKNavigationResponse",
        properties: &[("forMainFrame", Flag(true)), ("mainFrameNavigation", Strong)],
        ..BARE
    },
    Described {
        name: "WKPreferences",
        properties: &[
            ("siteSpecificQuirksModeEnabled", Flag(true)),
            ("javaEnabled", Flag(false)),
            ("plugInsEnabled", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "WKUserContentController",
        of_object: &[
            ("addBuffer:name:contentWorld:", Nothing),
            ("removeBufferWithName:contentWorld:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "WKWebExtensionContext",
        of_object: &[("commandForEvent:", Nothing), ("performCommandForKeyCommand:", Nothing)],
        ..BARE
    },
    Described {
        name: "WKWebExtensionMatchPattern",
        of_class: &[
            ("matchPatternWithString:", Make(&[])),
            ("matchPatternWithScheme:host:path:", Make(&[])),
        ],
        ..BARE
    },
    Described {
        name: "WKWebView",
        properties: &[
            ("allowsMagnification", Flag(false)),
            ("magnification", Real(1.0)),
            ("immersiveEnvironmentDelegate", Weak),
            ("refreshController", Strong),
        ],
        of_object: &[
            ("certificateChain", EmptyList),
            ("qualifiedServerTrust", Nothing),
            ("closeAllMediaPresentations", Nothing),
            ("printOperationWithPrintInfo:", Nothing),
            ("goBack:", Itself),
            ("goForward:", Itself),
            ("reload:", Itself),
            ("reloadFromOrigin:", Itself),
            ("stopLoading:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "WKWebViewConfiguration",
        properties: &[
            ("allowsImmersiveEnvironments", Flag(false)),
            ("userInterfaceDirectionPolicy", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "WKWebpagePreferences",
        properties: &[
            ("allowsJSHandleCreationInPageWorld", Flag(false)),
            ("alternateRequest", Strong),
            ("globalPrivacyControlEnabled", Flag(false)),
            ("lockdownModeEnabled", Flag(false)),
            ("overrideReferrer", Copied),
        ],
        ..BARE
    },
];

/// Registers missing WebKit classes, methods, and symbols.
pub(super) fn register(registry: &mut Registry) {
    describe(CLASSES);
    extend(EXTENSIONS);
    register_custom_methods();
    registry.data(
        "WKWebsiteDataTypeScreenTime",
        leak(string::make("WKWebsiteDataTypeScreenTime")),
    );
}

fn register_custom_methods() {
    let attributed = runtime::class_named("NSAttributedString");
    if attributed != 0 {
        class_methods(
            attributed,
            &[
                (
                    "loadFromHTMLWithData:options:completionHandler:",
                    attributed_load_html_data as usize,
                ),
                (
                    "loadFromHTMLWithString:options:completionHandler:",
                    attributed_load_html_string as usize,
                ),
                (
                    "loadFromHTMLWithFileURL:options:completionHandler:",
                    attributed_load_html_url as usize,
                ),
                (
                    "loadFromHTMLWithRequest:options:completionHandler:",
                    attributed_load_html_request as usize,
                ),
            ],
        );
    }

    let handle = runtime::class_named("WKJSHandle");
    if handle != 0 {
        methods(
            handle,
            &[("getWindowProxyFrameWithCompletionHandler:", complete_nil as usize)],
        );
    }

    let web_view = runtime::class_named("WKWebView");
    if web_view != 0 {
        methods(
            web_view,
            &[
                ("loadURL:", web_view_load_url as usize),
                (
                    "loadSimulatedRequest:withResponseHTMLString:",
                    web_view_load_simulated_html as usize,
                ),
                (
                    "loadSimulatedRequest:withResponse:responseData:",
                    web_view_load_simulated_data as usize,
                ),
                ("setMagnification:centeredAtPoint:", web_view_set_magnification as usize),
                ("obscuredContentInsets", web_view_obscured_insets as usize),
                ("setObscuredContentInsets:", web_view_set_obscured_insets as usize),
                (
                    "dismissImmersiveEnvironmentWithCompletionHandler:",
                    complete_void as usize,
                ),
                ("pauseAllMediaPlayback:", complete_void as usize),
                ("resumeAllMediaPlayback:", complete_void as usize),
                ("suspendAllMediaPlayback:", complete_void as usize),
                ("requestMediaPlaybackState:", complete_zero as usize),
                ("fetchDataOfTypes:completionHandler:", complete_empty_data as usize),
                ("restoreData:completionHandler:", complete_nil_error as usize),
            ],
        );
    }

    let data_store = runtime::class_named("WKWebsiteDataStore");
    if data_store != 0 {
        methods(
            data_store,
            &[
                ("fetchDataOfTypes:completionHandler:", complete_empty_data as usize),
                ("restoreData:completionHandler:", complete_nil_error as usize),
            ],
        );
    }
}

fn html_options_with_defaults(options: Id) -> Id {
    let mut pairs: Vec<(Id, Id)> = if options != 0 && collections::is_dictionary(options) {
        collections::dictionary_pairs(options)
    } else {
        Vec::new()
    };
    let has_type = pairs.iter().any(|(key, _)| string::get(*key) == "DocumentType");
    if !has_type {
        pairs.push((string::hand_out("DocumentType"), string::hand_out("NSHTML")));
    }
    let has_encoding = pairs.iter().any(|(key, _)| string::get(*key) == "CharacterEncoding");
    if !has_encoding {
        pairs.push((string::hand_out("CharacterEncoding"), collections::number_int(4)));
    }
    collections::dictionary_from(&pairs)
}

extern "C" fn attributed_load_html_data(class: Class, _: Sel, html_data: Id, options: Id, completion: usize) {
    let merged = html_options_with_defaults(options);
    let mut document_attributes: Id = 0;
    let mut error_out: Id = 0;
    let result = runtime::send(
        runtime::alloc_instance(class),
        "initWithData:options:documentAttributes:error:",
        &[
            html_data,
            merged,
            (&mut document_attributes as *mut Id) as usize,
            (&mut error_out as *mut Id) as usize,
        ],
    );
    answer_later(
        completion,
        [result, document_attributes, error_out],
        &[result, document_attributes, error_out],
    );
    if result != 0 {
        counted::release(result);
    }
}

extern "C" fn attributed_load_html_string(class: Class, _: Sel, html_string: Id, options: Id, completion: usize) {
    let text = if html_string != 0 {
        string::get(html_string)
    } else {
        String::new()
    };
    let html_data = data::make(text.as_bytes());
    attributed_load_html_data(class, 0, html_data, options, completion);
    counted::release(html_data);
}

extern "C" fn attributed_load_html_url(class: Class, _: Sel, url: Id, options: Id, completion: usize) {
    let merged = html_options_with_defaults(options);
    let mut document_attributes: Id = 0;
    let mut error_out: Id = 0;
    let result = runtime::send(
        runtime::alloc_instance(class),
        "initWithURL:options:documentAttributes:error:",
        &[
            url,
            merged,
            (&mut document_attributes as *mut Id) as usize,
            (&mut error_out as *mut Id) as usize,
        ],
    );
    answer_later(
        completion,
        [result, document_attributes, error_out],
        &[result, document_attributes, error_out],
    );
    if result != 0 {
        counted::release(result);
    }
}

extern "C" fn attributed_load_html_request(class: Class, _: Sel, request: Id, options: Id, completion: usize) {
    if request != 0 {
        let url = runtime::send(request, "URL", &[]);
        if url != 0 && runtime::responds(url, "isFileURL") && (runtime::send(url, "isFileURL", &[]) & 0xFF) != 0 {
            attributed_load_html_url(class, 0, url, options, completion);
            return;
        }
        let body = if runtime::responds(request, "HTTPBody") {
            runtime::send(request, "HTTPBody", &[])
        } else {
            0
        };
        if body != 0 {
            attributed_load_html_data(class, 0, body, options, completion);
            return;
        }
    }
    let error = counted::autorelease(crate::apple::services::extras::error(
        "NSURLErrorDomain",
        -1009,
        "Cannot load remote HTML request while offline.",
    ));
    answer_later(completion, [0, 0, error], &[error]);
}

extern "C" fn web_view_load_url(this: Id, _: Sel, url: Id) -> Id {
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    runtime::send(this, "loadRequest:", &[request])
}

extern "C" fn web_view_load_simulated_html(this: Id, _: Sel, request: Id, html: Id) -> Id {
    let url = if request != 0 {
        runtime::send(request, "URL", &[])
    } else {
        0
    };
    runtime::send(this, "loadHTMLString:baseURL:", &[html, url])
}

extern "C" fn web_view_load_simulated_data(this: Id, _: Sel, request: Id, _response: Id, response_data: Id) -> Id {
    let html = string::hand_out(&String::from_utf8_lossy(&data::bytes(response_data)));
    web_view_load_simulated_html(this, 0, request, html)
}

extern "C" fn web_view_set_magnification(this: Id, _: Sel, factor: f64, _point: Point) {
    property_set(this, "magnification", factor.to_bits());
}

extern "C" fn web_view_obscured_insets(this: Id, _: Sel) -> Insets {
    Insets {
        top: property_get(this, "wkObscuredTop").map_or(0.0, f64::from_bits),
        left: property_get(this, "wkObscuredLeft").map_or(0.0, f64::from_bits),
        bottom: property_get(this, "wkObscuredBottom").map_or(0.0, f64::from_bits),
        right: property_get(this, "wkObscuredRight").map_or(0.0, f64::from_bits),
    }
}

extern "C" fn web_view_set_obscured_insets(this: Id, _: Sel, insets: Insets) {
    property_set(this, "wkObscuredTop", insets.top.to_bits());
    property_set(this, "wkObscuredLeft", insets.left.to_bits());
    property_set(this, "wkObscuredBottom", insets.bottom.to_bits());
    property_set(this, "wkObscuredRight", insets.right.to_bits());
}

extern "C" fn complete_void(_this: Id, _: Sel, completion: usize) {
    answer_later(completion, [0, 0, 0], &[]);
}

extern "C" fn complete_nil(_this: Id, _: Sel, completion: usize) {
    answer_later(completion, [0, 0, 0], &[]);
}

extern "C" fn complete_zero(_this: Id, _: Sel, completion: usize) {
    answer_later(completion, [0, 0, 0], &[]);
}

extern "C" fn complete_empty_data(_this: Id, _: Sel, _types: usize, completion: usize) {
    let empty = data::make(&[]);
    answer_later(completion, [empty, 0, 0], &[empty]);
    counted::release(empty);
}

extern "C" fn complete_nil_error(_this: Id, _: Sel, _input: Id, completion: usize) {
    answer_later(completion, [0, 0, 0], &[]);
}
