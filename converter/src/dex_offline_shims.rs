//! Offline network DEX call-matching rules for `URL`, Apache `HttpClient`, and client dispatch.
//!
//! Used by `dex_runtime_shims.rs` to redirect Android Java networking calls at safe method-call
//! boundaries (`invoke-virtual`, `invoke-interface`, `invoke-static`, and `/range` variants) into
//! Game Bridge's `offline/java` adapters without ever rewriting constructors (`<init>`). Uses
//! `dex_offline_client_shims` and `dex_tables::MethodSpec`.
//!
//! Main parts, in order: helper class constants, `URL` and Apache `MethodSpec` definitions,
//! `OfflineShimFlags`, `match_offline_call()`, and Apache family matching helpers.

use std::collections::HashMap;

use crate::dex_offline_client_shims::{match_client_call, match_static_offline};
use crate::dex_tables::MethodSpec;

const NETWORK_CLASS: &str = "Ldev/braxten/gamebridge/OfflineNetwork;";
const APACHE_CLASS: &str = "Ldev/braxten/gamebridge/OfflineApache;";
const SHADED_BOYE_CLASS: &str = "Ldev/braxten/gamebridge/OfflineShadedBoye;";
const SHADED_MSEBERA_CLASS: &str = "Ldev/braxten/gamebridge/OfflineShadedMsebera;";

const APACHE_CLIENT_CLASSES: &[&str] = &[
    "Lorg/apache/http/client/HttpClient;",
    "Lorg/apache/http/impl/client/AbstractHttpClient;",
    "Lorg/apache/http/impl/client/DefaultHttpClient;",
    "Lorg/apache/http/impl/client/CloseableHttpClient;",
    "Landroid/net/http/AndroidHttpClient;",
];

const BOYE_CLIENT_CLASSES: &[&str] = &[
    "Lch/boye/httpclientandroidlib/client/HttpClient;",
    "Lch/boye/httpclientandroidlib/impl/client/AbstractHttpClient;",
    "Lch/boye/httpclientandroidlib/impl/client/DefaultHttpClient;",
    "Lch/boye/httpclientandroidlib/impl/client/CloseableHttpClient;",
];

const MSEBERA_CLIENT_CLASSES: &[&str] = &[
    "Lcz/msebera/android/httpclient/client/HttpClient;",
    "Lcz/msebera/android/httpclient/impl/client/AbstractHttpClient;",
    "Lcz/msebera/android/httpclient/impl/client/DefaultHttpClient;",
    "Lcz/msebera/android/httpclient/impl/client/CloseableHttpClient;",
];

// ---- URL / HttpURLConnection ----
const URL_OPEN_CONNECTION: MethodSpec = MethodSpec {
    class_descriptor: NETWORK_CLASS,
    method_name: "openConnection",
    return_type: "Ljava/net/URLConnection;",
    parameter_types: &["Ljava/net/URL;"],
};
const URL_OPEN_CONNECTION_PROXY: MethodSpec = MethodSpec {
    class_descriptor: NETWORK_CLASS,
    method_name: "openConnection",
    return_type: "Ljava/net/URLConnection;",
    parameter_types: &["Ljava/net/URL;", "Ljava/net/Proxy;"],
};
const URL_OPEN_STREAM: MethodSpec = MethodSpec {
    class_descriptor: NETWORK_CLASS,
    method_name: "openStream",
    return_type: "Ljava/io/InputStream;",
    parameter_types: &["Ljava/net/URL;"],
};

// ---- Standard Apache HttpClient ----
const APACHE_EXECUTE_URI: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Lorg/apache/http/HttpResponse;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/client/methods/HttpUriRequest;",
    ],
};
const APACHE_EXECUTE_URI_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Lorg/apache/http/HttpResponse;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/client/methods/HttpUriRequest;",
        "Lorg/apache/http/protocol/HttpContext;",
    ],
};
const APACHE_EXECUTE_HOST: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Lorg/apache/http/HttpResponse;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/HttpHost;",
        "Lorg/apache/http/HttpRequest;",
    ],
};
const APACHE_EXECUTE_HOST_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Lorg/apache/http/HttpResponse;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/HttpHost;",
        "Lorg/apache/http/HttpRequest;",
        "Lorg/apache/http/protocol/HttpContext;",
    ],
};
const APACHE_EXECUTE_URI_HANDLER: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Ljava/lang/Object;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/client/methods/HttpUriRequest;",
        "Lorg/apache/http/client/ResponseHandler;",
    ],
};
const APACHE_EXECUTE_URI_HANDLER_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Ljava/lang/Object;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/client/methods/HttpUriRequest;",
        "Lorg/apache/http/client/ResponseHandler;",
        "Lorg/apache/http/protocol/HttpContext;",
    ],
};
const APACHE_EXECUTE_HOST_HANDLER: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Ljava/lang/Object;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/HttpHost;",
        "Lorg/apache/http/HttpRequest;",
        "Lorg/apache/http/client/ResponseHandler;",
    ],
};
const APACHE_EXECUTE_HOST_HANDLER_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: APACHE_CLASS,
    method_name: "execute",
    return_type: "Ljava/lang/Object;",
    parameter_types: &[
        "Lorg/apache/http/client/HttpClient;",
        "Lorg/apache/http/HttpHost;",
        "Lorg/apache/http/HttpRequest;",
        "Lorg/apache/http/client/ResponseHandler;",
        "Lorg/apache/http/protocol/HttpContext;",
    ],
};

// ---- Shaded Apache (ch.boye.httpclientandroidlib & cz.msebera.android.httpclient) ----
const BOYE_EXECUTE_URI: MethodSpec = MethodSpec {
    class_descriptor: SHADED_BOYE_CLASS,
    method_name: "execute",
    return_type: "Lch/boye/httpclientandroidlib/HttpResponse;",
    parameter_types: &[
        "Lch/boye/httpclientandroidlib/client/HttpClient;",
        "Lch/boye/httpclientandroidlib/client/methods/HttpUriRequest;",
    ],
};
const BOYE_EXECUTE_URI_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: SHADED_BOYE_CLASS,
    method_name: "execute",
    return_type: "Lch/boye/httpclientandroidlib/HttpResponse;",
    parameter_types: &[
        "Lch/boye/httpclientandroidlib/client/HttpClient;",
        "Lch/boye/httpclientandroidlib/client/methods/HttpUriRequest;",
        "Lch/boye/httpclientandroidlib/protocol/HttpContext;",
    ],
};
const BOYE_EXECUTE_HOST: MethodSpec = MethodSpec {
    class_descriptor: SHADED_BOYE_CLASS,
    method_name: "execute",
    return_type: "Lch/boye/httpclientandroidlib/HttpResponse;",
    parameter_types: &[
        "Lch/boye/httpclientandroidlib/client/HttpClient;",
        "Lch/boye/httpclientandroidlib/HttpHost;",
        "Lch/boye/httpclientandroidlib/HttpRequest;",
    ],
};
const BOYE_EXECUTE_HOST_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: SHADED_BOYE_CLASS,
    method_name: "execute",
    return_type: "Lch/boye/httpclientandroidlib/HttpResponse;",
    parameter_types: &[
        "Lch/boye/httpclientandroidlib/client/HttpClient;",
        "Lch/boye/httpclientandroidlib/HttpHost;",
        "Lch/boye/httpclientandroidlib/HttpRequest;",
        "Lch/boye/httpclientandroidlib/protocol/HttpContext;",
    ],
};
const MSEBERA_EXECUTE_URI: MethodSpec = MethodSpec {
    class_descriptor: SHADED_MSEBERA_CLASS,
    method_name: "execute",
    return_type: "Lcz/msebera/android/httpclient/HttpResponse;",
    parameter_types: &[
        "Lcz/msebera/android/httpclient/client/HttpClient;",
        "Lcz/msebera/android/httpclient/client/methods/HttpUriRequest;",
    ],
};
const MSEBERA_EXECUTE_URI_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: SHADED_MSEBERA_CLASS,
    method_name: "execute",
    return_type: "Lcz/msebera/android/httpclient/HttpResponse;",
    parameter_types: &[
        "Lcz/msebera/android/httpclient/client/HttpClient;",
        "Lcz/msebera/android/httpclient/client/methods/HttpUriRequest;",
        "Lcz/msebera/android/httpclient/protocol/HttpContext;",
    ],
};
const MSEBERA_EXECUTE_HOST: MethodSpec = MethodSpec {
    class_descriptor: SHADED_MSEBERA_CLASS,
    method_name: "execute",
    return_type: "Lcz/msebera/android/httpclient/HttpResponse;",
    parameter_types: &[
        "Lcz/msebera/android/httpclient/client/HttpClient;",
        "Lcz/msebera/android/httpclient/HttpHost;",
        "Lcz/msebera/android/httpclient/HttpRequest;",
    ],
};
const MSEBERA_EXECUTE_HOST_CONTEXT: MethodSpec = MethodSpec {
    class_descriptor: SHADED_MSEBERA_CLASS,
    method_name: "execute",
    return_type: "Lcz/msebera/android/httpclient/HttpResponse;",
    parameter_types: &[
        "Lcz/msebera/android/httpclient/client/HttpClient;",
        "Lcz/msebera/android/httpclient/HttpHost;",
        "Lcz/msebera/android/httpclient/HttpRequest;",
        "Lcz/msebera/android/httpclient/protocol/HttpContext;",
    ],
};

/// Toggle for offline network DEX shims during APK conversion.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct OfflineShimFlags {
    pub enabled: bool,
}

impl OfflineShimFlags {
    /// Enables all offline network call redirects (dormant at runtime unless Record/Offline is set).
    pub fn all() -> Self {
        Self { enabled: true }
    }
}

/// Matches an invoke instruction (`0x6E`, `0x71`, `0x72`, `0x74`, `0x77`, `0x78`) against offline hooks.
pub fn match_offline_call(
    opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
    interfaces: &HashMap<String, Vec<String>>,
    flags: OfflineShimFlags,
) -> Option<(MethodSpec, u8, &'static str)> {
    if !flags.enabled {
        return None;
    }
    let static_opcode = match opcode {
        0x6E | 0x71 | 0x72 => 0x71,
        0x74 | 0x77 | 0x78 => 0x77,
        _ => return None,
    };
    if matches!(opcode, 0x71 | 0x77) {
        return match_static_offline(static_opcode, class_name, method_name, signature);
    }

    if class_name == "Ljava/net/URL;" {
        let spec = match (method_name, signature) {
            ("openConnection", "()Ljava/net/URLConnection;") => URL_OPEN_CONNECTION,
            ("openConnection", "(Ljava/net/Proxy;)Ljava/net/URLConnection;") => URL_OPEN_CONNECTION_PROXY,
            ("openStream", "()Ljava/io/InputStream;") => URL_OPEN_STREAM,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline URLConnection hook"));
    }

    if let Some(matched) = match_apache(
        static_opcode,
        class_name,
        method_name,
        signature,
        superclasses,
        interfaces,
    ) {
        return Some(matched);
    }
    match_client_call(static_opcode, class_name, method_name, signature, superclasses)
}

fn match_apache(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
    interfaces: &HashMap<String, Vec<String>>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if method_name != "execute" {
        return None;
    }
    if is_subtype_or_impl(class_name, APACHE_CLIENT_CLASSES, superclasses, interfaces) {
        let spec = match signature {
            "(Lorg/apache/http/client/methods/HttpUriRequest;)Lorg/apache/http/HttpResponse;" => APACHE_EXECUTE_URI,
            "(Lorg/apache/http/client/methods/HttpUriRequest;Lorg/apache/http/protocol/HttpContext;)Lorg/apache/http/HttpResponse;" => APACHE_EXECUTE_URI_CONTEXT,
            "(Lorg/apache/http/HttpHost;Lorg/apache/http/HttpRequest;)Lorg/apache/http/HttpResponse;" => APACHE_EXECUTE_HOST,
            "(Lorg/apache/http/HttpHost;Lorg/apache/http/HttpRequest;Lorg/apache/http/protocol/HttpContext;)Lorg/apache/http/HttpResponse;" => APACHE_EXECUTE_HOST_CONTEXT,
            "(Lorg/apache/http/client/methods/HttpUriRequest;Lorg/apache/http/client/ResponseHandler;)Ljava/lang/Object;" => APACHE_EXECUTE_URI_HANDLER,
            "(Lorg/apache/http/client/methods/HttpUriRequest;Lorg/apache/http/client/ResponseHandler;Lorg/apache/http/protocol/HttpContext;)Ljava/lang/Object;" => APACHE_EXECUTE_URI_HANDLER_CONTEXT,
            "(Lorg/apache/http/HttpHost;Lorg/apache/http/HttpRequest;Lorg/apache/http/client/ResponseHandler;)Ljava/lang/Object;" => APACHE_EXECUTE_HOST_HANDLER,
            "(Lorg/apache/http/HttpHost;Lorg/apache/http/HttpRequest;Lorg/apache/http/client/ResponseHandler;Lorg/apache/http/protocol/HttpContext;)Ljava/lang/Object;" => APACHE_EXECUTE_HOST_HANDLER_CONTEXT,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline Apache HttpClient hook"));
    }
    if is_subtype_or_impl(class_name, BOYE_CLIENT_CLASSES, superclasses, interfaces) {
        let spec = match signature {
            "(Lch/boye/httpclientandroidlib/client/methods/HttpUriRequest;)Lch/boye/httpclientandroidlib/HttpResponse;" => BOYE_EXECUTE_URI,
            "(Lch/boye/httpclientandroidlib/client/methods/HttpUriRequest;Lch/boye/httpclientandroidlib/protocol/HttpContext;)Lch/boye/httpclientandroidlib/HttpResponse;" => BOYE_EXECUTE_URI_CONTEXT,
            "(Lch/boye/httpclientandroidlib/HttpHost;Lch/boye/httpclientandroidlib/HttpRequest;)Lch/boye/httpclientandroidlib/HttpResponse;" => BOYE_EXECUTE_HOST,
            "(Lch/boye/httpclientandroidlib/HttpHost;Lch/boye/httpclientandroidlib/HttpRequest;Lch/boye/httpclientandroidlib/protocol/HttpContext;)Lch/boye/httpclientandroidlib/HttpResponse;" => BOYE_EXECUTE_HOST_CONTEXT,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline shaded Apache (ch.boye) hook"));
    }
    if is_subtype_or_impl(class_name, MSEBERA_CLIENT_CLASSES, superclasses, interfaces) {
        let spec = match signature {
            "(Lcz/msebera/android/httpclient/client/methods/HttpUriRequest;)Lcz/msebera/android/httpclient/HttpResponse;" => MSEBERA_EXECUTE_URI,
            "(Lcz/msebera/android/httpclient/client/methods/HttpUriRequest;Lcz/msebera/android/httpclient/protocol/HttpContext;)Lcz/msebera/android/httpclient/HttpResponse;" => MSEBERA_EXECUTE_URI_CONTEXT,
            "(Lcz/msebera/android/httpclient/HttpHost;Lcz/msebera/android/httpclient/HttpRequest;)Lcz/msebera/android/httpclient/HttpResponse;" => MSEBERA_EXECUTE_HOST,
            "(Lcz/msebera/android/httpclient/HttpHost;Lcz/msebera/android/httpclient/HttpRequest;Lcz/msebera/android/httpclient/protocol/HttpContext;)Lcz/msebera/android/httpclient/HttpResponse;" => MSEBERA_EXECUTE_HOST_CONTEXT,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline shaded Apache (cz.msebera) hook"));
    }
    None
}

fn is_subtype_or_impl(
    class_name: &str,
    targets: &[&str],
    superclasses: &HashMap<String, String>,
    interfaces: &HashMap<String, Vec<String>>,
) -> bool {
    let mut pending: Vec<&str> = vec![class_name];
    let mut visited: Vec<&str> = Vec::new();
    while let Some(current) = pending.pop() {
        if visited.contains(&current) || visited.len() >= 64 {
            continue;
        }
        visited.push(current);
        if targets.contains(&current) {
            return true;
        }
        if let Some(implemented) = interfaces.get(current) {
            for interface_name in implemented {
                pending.push(interface_name.as_str());
            }
        }
        if let Some(parent) = superclasses.get(current) {
            pending.push(parent.as_str());
        }
    }
    false
}
