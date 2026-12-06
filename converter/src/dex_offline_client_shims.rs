//! Offline DEX call-matching rules for Connectivity, OkHttp, WebView, DownloadManager, and Sockets.
//!
//! Used by `dex_offline_shims.rs` to match non-Apache Java networking and reachability call sites
//! (`ConnectivityManager`, `NetworkInfo`, `NetworkCapabilities`, `WifiManager`, OkHttp 2/3/4,
//! `WebView`/`ServiceWorkerController`, `DownloadManager`, and Java `Socket`/`InetAddress`).
//!
//! Main parts, in order: helper class constants, `MethodSpec` definitions, static DNS matcher,
//! and virtual/interface matchers for each client family.

use std::collections::HashMap;

use crate::dex_tables::MethodSpec;

const CONNECTIVITY_CLASS: &str = "Ldev/braxten/gamebridge/OfflineConnectivity;";
const OKHTTP2_CLASS: &str = "Ldev/braxten/gamebridge/OfflineOkHttp2;";
const OKHTTP3_CLASS: &str = "Ldev/braxten/gamebridge/OfflineOkHttp3;";
const WEBVIEW_CLASS: &str = "Ldev/braxten/gamebridge/OfflineWebView;";
const DOWNLOAD_CLASS: &str = "Ldev/braxten/gamebridge/OfflineDownloadManager;";
const SOCKET_CLASS: &str = "Ldev/braxten/gamebridge/OfflineSockets;";

// ---- Connectivity & Reachability ----
const CONN_ACTIVE_INFO: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "getActiveNetworkInfo",
    return_type: "Landroid/net/NetworkInfo;",
    parameter_types: &["Landroid/net/ConnectivityManager;"],
};
const CONN_INFO_TYPE: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "getNetworkInfo",
    return_type: "Landroid/net/NetworkInfo;",
    parameter_types: &["Landroid/net/ConnectivityManager;", "I"],
};
const CONN_INFO_NET: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "getNetworkInfo",
    return_type: "Landroid/net/NetworkInfo;",
    parameter_types: &["Landroid/net/ConnectivityManager;", "Landroid/net/Network;"],
};
const CONN_ACTIVE_NET: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "getActiveNetwork",
    return_type: "Landroid/net/Network;",
    parameter_types: &["Landroid/net/ConnectivityManager;"],
};
const CONN_NET_CAPS: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "getNetworkCapabilities",
    return_type: "Landroid/net/NetworkCapabilities;",
    parameter_types: &["Landroid/net/ConnectivityManager;", "Landroid/net/Network;"],
};
const NETINFO_CONNECTED: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "isConnected",
    return_type: "Z",
    parameter_types: &["Landroid/net/NetworkInfo;"],
};
const NETINFO_CONNECTING: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "isConnectedOrConnecting",
    return_type: "Z",
    parameter_types: &["Landroid/net/NetworkInfo;"],
};
const NETINFO_AVAILABLE: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "isAvailable",
    return_type: "Z",
    parameter_types: &["Landroid/net/NetworkInfo;"],
};
const NETCAPS_CAPABILITY: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "hasCapability",
    return_type: "Z",
    parameter_types: &["Landroid/net/NetworkCapabilities;", "I"],
};
const NETCAPS_TRANSPORT: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "hasTransport",
    return_type: "Z",
    parameter_types: &["Landroid/net/NetworkCapabilities;", "I"],
};
const WIFI_ENABLED: MethodSpec = MethodSpec {
    class_descriptor: CONNECTIVITY_CLASS,
    method_name: "isWifiEnabled",
    return_type: "Z",
    parameter_types: &["Landroid/net/wifi/WifiManager;"],
};

// ---- OkHttp 2 & OkHttp 3/4 ----
const OKHTTP2_NEW_CALL: MethodSpec = MethodSpec {
    class_descriptor: OKHTTP2_CLASS,
    method_name: "newCall",
    return_type: "Lcom/squareup/okhttp/Call;",
    parameter_types: &["Lcom/squareup/okhttp/OkHttpClient;", "Lcom/squareup/okhttp/Request;"],
};
const OKHTTP3_BUILDER_BUILD: MethodSpec = MethodSpec {
    class_descriptor: OKHTTP3_CLASS,
    method_name: "build",
    return_type: "Lokhttp3/OkHttpClient;",
    parameter_types: &["Lokhttp3/OkHttpClient$Builder;"],
};
const OKHTTP3_NEW_BUILDER: MethodSpec = MethodSpec {
    class_descriptor: OKHTTP3_CLASS,
    method_name: "newBuilder",
    return_type: "Lokhttp3/OkHttpClient$Builder;",
    parameter_types: &["Lokhttp3/OkHttpClient;"],
};
const OKHTTP3_NEW_CALL: MethodSpec = MethodSpec {
    class_descriptor: OKHTTP3_CLASS,
    method_name: "newCall",
    return_type: "Lokhttp3/Call;",
    parameter_types: &["Lokhttp3/OkHttpClient;", "Lokhttp3/Request;"],
};

// ---- WebView & Service Workers ----
const WEBVIEW_SET_CLIENT: MethodSpec = MethodSpec {
    class_descriptor: WEBVIEW_CLASS,
    method_name: "setWebViewClient",
    return_type: "V",
    parameter_types: &["Landroid/webkit/WebView;", "Landroid/webkit/WebViewClient;"],
};
const WEBVIEW_LOAD_URL: MethodSpec = MethodSpec {
    class_descriptor: WEBVIEW_CLASS,
    method_name: "loadUrl",
    return_type: "V",
    parameter_types: &["Landroid/webkit/WebView;", "Ljava/lang/String;"],
};
const WEBVIEW_LOAD_URL_HEADERS: MethodSpec = MethodSpec {
    class_descriptor: WEBVIEW_CLASS,
    method_name: "loadUrl",
    return_type: "V",
    parameter_types: &["Landroid/webkit/WebView;", "Ljava/lang/String;", "Ljava/util/Map;"],
};
const WEBVIEW_LOAD_DATA_BASE: MethodSpec = MethodSpec {
    class_descriptor: WEBVIEW_CLASS,
    method_name: "loadDataWithBaseURL",
    return_type: "V",
    parameter_types: &[
        "Landroid/webkit/WebView;",
        "Ljava/lang/String;",
        "Ljava/lang/String;",
        "Ljava/lang/String;",
        "Ljava/lang/String;",
        "Ljava/lang/String;",
    ],
};
const SERVICE_WORKER_SET_CLIENT: MethodSpec = MethodSpec {
    class_descriptor: WEBVIEW_CLASS,
    method_name: "setServiceWorkerClient",
    return_type: "V",
    parameter_types: &[
        "Landroid/webkit/ServiceWorkerController;",
        "Landroid/webkit/ServiceWorkerClient;",
    ],
};

// ---- DownloadManager ----
const DOWNLOAD_ENQUEUE: MethodSpec = MethodSpec {
    class_descriptor: DOWNLOAD_CLASS,
    method_name: "enqueue",
    return_type: "J",
    parameter_types: &["Landroid/app/DownloadManager;", "Landroid/app/DownloadManager$Request;"],
};
const DOWNLOAD_QUERY: MethodSpec = MethodSpec {
    class_descriptor: DOWNLOAD_CLASS,
    method_name: "query",
    return_type: "Landroid/database/Cursor;",
    parameter_types: &["Landroid/app/DownloadManager;", "Landroid/app/DownloadManager$Query;"],
};
const DOWNLOAD_OPEN_FILE: MethodSpec = MethodSpec {
    class_descriptor: DOWNLOAD_CLASS,
    method_name: "openDownloadedFile",
    return_type: "Landroid/os/ParcelFileDescriptor;",
    parameter_types: &["Landroid/app/DownloadManager;", "J"],
};
const DOWNLOAD_GET_URI: MethodSpec = MethodSpec {
    class_descriptor: DOWNLOAD_CLASS,
    method_name: "getUriForDownloadedFile",
    return_type: "Landroid/net/Uri;",
    parameter_types: &["Landroid/app/DownloadManager;", "J"],
};
const DOWNLOAD_REMOVE: MethodSpec = MethodSpec {
    class_descriptor: DOWNLOAD_CLASS,
    method_name: "remove",
    return_type: "I",
    parameter_types: &["Landroid/app/DownloadManager;", "[J"],
};

// ---- Plain Java Sockets & DNS ----
const INET_GET_BY_NAME: MethodSpec = MethodSpec {
    class_descriptor: SOCKET_CLASS,
    method_name: "getByName",
    return_type: "Ljava/net/InetAddress;",
    parameter_types: &["Ljava/lang/String;"],
};
const INET_GET_ALL_BY_NAME: MethodSpec = MethodSpec {
    class_descriptor: SOCKET_CLASS,
    method_name: "getAllByName",
    return_type: "[Ljava/net/InetAddress;",
    parameter_types: &["Ljava/lang/String;"],
};
const SOCKET_CONNECT_ONE: MethodSpec = MethodSpec {
    class_descriptor: SOCKET_CLASS,
    method_name: "connect",
    return_type: "V",
    parameter_types: &["Ljava/net/Socket;", "Ljava/net/SocketAddress;"],
};
const SOCKET_CONNECT_TWO: MethodSpec = MethodSpec {
    class_descriptor: SOCKET_CLASS,
    method_name: "connect",
    return_type: "V",
    parameter_types: &["Ljava/net/Socket;", "Ljava/net/SocketAddress;", "I"],
};
const SOCKET_FACTORY_HOST_PORT: MethodSpec = MethodSpec {
    class_descriptor: SOCKET_CLASS,
    method_name: "createSocket",
    return_type: "Ljava/net/Socket;",
    parameter_types: &["Ljavax/net/SocketFactory;", "Ljava/lang/String;", "I"],
};

/// Matches static `InetAddress` DNS lookup call sites.
pub(crate) fn match_static_offline(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
) -> Option<(MethodSpec, u8, &'static str)> {
    if class_name == "Ljava/net/InetAddress;" {
        let spec = match (method_name, signature) {
            ("getByName", "(Ljava/lang/String;)Ljava/net/InetAddress;") => INET_GET_BY_NAME,
            ("getAllByName", "(Ljava/lang/String;)[Ljava/net/InetAddress;") => INET_GET_ALL_BY_NAME,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline Java DNS hook"));
    }
    None
}

/// Matches Connectivity, OkHttp 2/3/4, WebView, DownloadManager, and Java Socket call sites.
pub(crate) fn match_client_call(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if let Some(matched) = match_connectivity(static_opcode, class_name, method_name, signature, superclasses) {
        return Some(matched);
    }
    if let Some(matched) = match_okhttp(static_opcode, class_name, method_name, signature, superclasses) {
        return Some(matched);
    }
    if let Some(matched) = match_webview_and_downloads(static_opcode, class_name, method_name, signature, superclasses)
    {
        return Some(matched);
    }
    match_sockets(static_opcode, class_name, method_name, signature, superclasses)
}

fn match_connectivity(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if is_subclass(class_name, "Landroid/net/ConnectivityManager;", superclasses) {
        let spec = match (method_name, signature) {
            ("getActiveNetworkInfo", "()Landroid/net/NetworkInfo;") => CONN_ACTIVE_INFO,
            ("getNetworkInfo", "(I)Landroid/net/NetworkInfo;") => CONN_INFO_TYPE,
            ("getNetworkInfo", "(Landroid/net/Network;)Landroid/net/NetworkInfo;") => CONN_INFO_NET,
            ("getActiveNetwork", "()Landroid/net/Network;") => CONN_ACTIVE_NET,
            ("getNetworkCapabilities", "(Landroid/net/Network;)Landroid/net/NetworkCapabilities;") => CONN_NET_CAPS,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline connectivity status hook"));
    }
    if is_subclass(class_name, "Landroid/net/NetworkInfo;", superclasses) {
        let spec = match (method_name, signature) {
            ("isConnected", "()Z") => NETINFO_CONNECTED,
            ("isConnectedOrConnecting", "()Z") => NETINFO_CONNECTING,
            ("isAvailable", "()Z") => NETINFO_AVAILABLE,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline NetworkInfo hook"));
    }
    if is_subclass(class_name, "Landroid/net/NetworkCapabilities;", superclasses) {
        let spec = match (method_name, signature) {
            ("hasCapability", "(I)Z") => NETCAPS_CAPABILITY,
            ("hasTransport", "(I)Z") => NETCAPS_TRANSPORT,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline NetworkCapabilities hook"));
    }
    if is_subclass(class_name, "Landroid/net/wifi/WifiManager;", superclasses)
        && method_name == "isWifiEnabled"
        && signature == "()Z"
    {
        return Some((WIFI_ENABLED, static_opcode, "Offline WifiManager hook"));
    }
    None
}

fn match_okhttp(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if is_subclass(class_name, "Lcom/squareup/okhttp/OkHttpClient;", superclasses)
        && method_name == "newCall"
        && signature == "(Lcom/squareup/okhttp/Request;)Lcom/squareup/okhttp/Call;"
    {
        return Some((OKHTTP2_NEW_CALL, static_opcode, "Offline OkHttp2 hook"));
    }
    if is_subclass(class_name, "Lokhttp3/OkHttpClient$Builder;", superclasses)
        && method_name == "build"
        && signature == "()Lokhttp3/OkHttpClient;"
    {
        return Some((OKHTTP3_BUILDER_BUILD, static_opcode, "Offline OkHttp3 Builder hook"));
    }
    if is_subclass(class_name, "Lokhttp3/OkHttpClient;", superclasses) {
        let spec = match (method_name, signature) {
            ("newBuilder", "()Lokhttp3/OkHttpClient$Builder;") => OKHTTP3_NEW_BUILDER,
            ("newCall", "(Lokhttp3/Request;)Lokhttp3/Call;") => OKHTTP3_NEW_CALL,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline OkHttp3 client hook"));
    }
    None
}

fn match_webview_and_downloads(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if is_subclass(class_name, "Landroid/webkit/WebView;", superclasses) {
        let spec = match (method_name, signature) {
            ("setWebViewClient", "(Landroid/webkit/WebViewClient;)V") => WEBVIEW_SET_CLIENT,
            ("loadUrl", "(Ljava/lang/String;)V") => WEBVIEW_LOAD_URL,
            ("loadUrl", "(Ljava/lang/String;Ljava/util/Map;)V") => WEBVIEW_LOAD_URL_HEADERS,
            (
                "loadDataWithBaseURL",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
            ) => WEBVIEW_LOAD_DATA_BASE,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline WebView hook"));
    }
    if is_subclass(class_name, "Landroid/webkit/ServiceWorkerController;", superclasses)
        && method_name == "setServiceWorkerClient"
        && signature == "(Landroid/webkit/ServiceWorkerClient;)V"
    {
        return Some((
            SERVICE_WORKER_SET_CLIENT,
            static_opcode,
            "Offline ServiceWorkerController hook",
        ));
    }
    if is_subclass(class_name, "Landroid/app/DownloadManager;", superclasses) {
        let spec = match (method_name, signature) {
            ("enqueue", "(Landroid/app/DownloadManager$Request;)J") => DOWNLOAD_ENQUEUE,
            ("query", "(Landroid/app/DownloadManager$Query;)Landroid/database/Cursor;") => DOWNLOAD_QUERY,
            ("openDownloadedFile", "(J)Landroid/os/ParcelFileDescriptor;") => DOWNLOAD_OPEN_FILE,
            ("getUriForDownloadedFile", "(J)Landroid/net/Uri;") => DOWNLOAD_GET_URI,
            ("remove", "([J)I") => DOWNLOAD_REMOVE,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline DownloadManager hook"));
    }
    None
}

fn match_sockets(
    static_opcode: u8,
    class_name: &str,
    method_name: &str,
    signature: &str,
    superclasses: &HashMap<String, String>,
) -> Option<(MethodSpec, u8, &'static str)> {
    if is_subclass(class_name, "Ljava/net/Socket;", superclasses) {
        let spec = match (method_name, signature) {
            ("connect", "(Ljava/net/SocketAddress;)V") => SOCKET_CONNECT_ONE,
            ("connect", "(Ljava/net/SocketAddress;I)V") => SOCKET_CONNECT_TWO,
            _ => return None,
        };
        return Some((spec, static_opcode, "Offline Java Socket hook"));
    }
    if is_subclass(class_name, "Ljavax/net/SocketFactory;", superclasses)
        && !is_subclass(class_name, "Ljavax/net/ssl/SSLSocketFactory;", superclasses)
        && method_name == "createSocket"
        && signature == "(Ljava/lang/String;I)Ljava/net/Socket;"
    {
        return Some((
            SOCKET_FACTORY_HOST_PORT,
            static_opcode,
            "Offline Java SocketFactory hook",
        ));
    }
    None
}

fn is_subclass(class_name: &str, ancestor: &str, superclasses: &HashMap<String, String>) -> bool {
    let mut current = class_name;
    for _ in 0..32 {
        if current == ancestor {
            return true;
        }
        let Some(parent) = superclasses.get(current) else {
            return false;
        };
        current = parent.as_str();
    }
    false
}
