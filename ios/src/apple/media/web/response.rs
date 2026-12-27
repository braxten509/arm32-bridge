//! `NSURLResponse`, `NSHTTPURLResponse`, `NSURLCache`, and `NSURLAuthenticationChallenge`.
//!
//! Used by `super::register` and tested by `super::web_tests`. No server answers here, so game or
//! test code that constructs response, cache, or challenge objects reads back what it passed in.
//! Uses `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::fw::{collections, string}`.
//!
//! Main parts, in order: cache capacity constants and shared-cache static, `register`, response
//! methods, authentication challenge methods, and URL cache methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_copy, property_set_object};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::sync::Mutex;

/// `NSURLResponseUnknownLength`.
const UNKNOWN_CONTENT_LENGTH: i64 = -1;
/// iOS's default shared URL cache memory capacity (512 KB).
const DEFAULT_CACHE_MEMORY_BYTES: usize = 512 * 1024;
/// iOS's default shared URL cache disk capacity (10 MB).
const DEFAULT_CACHE_DISK_BYTES: usize = 10 * 1024 * 1024;

// NSURLCache: capacities only. Nothing is ever loaded from the network, so usage stays 0.
static SHARED_URL_CACHE: Mutex<Id> = Mutex::new(0);

/// Registers `NSURLResponse`, `NSHTTPURLResponse`, `NSURLCache`, and `NSURLAuthenticationChallenge`.
pub(super) fn register() {
    let response = define_class("NSURLResponse", "NSObject", 8);
    methods(
        response,
        &[
            (
                "initWithURL:MIMEType:expectedContentLength:textEncodingName:",
                response_init as usize,
            ),
            ("URL", response_url as usize),
            ("MIMEType", response_mime_type as usize),
            ("textEncodingName", response_text_encoding as usize),
            ("expectedContentLength", response_expected_length as usize),
            ("suggestedFilename", response_suggested_filename as usize),
        ],
    );

    let http = define_class("NSHTTPURLResponse", "NSURLResponse", 8);
    methods(
        http,
        &[
            (
                "initWithURL:statusCode:HTTPVersion:headerFields:",
                http_response_init as usize,
            ),
            ("statusCode", http_status as usize),
            ("allHeaderFields", http_all_headers as usize),
        ],
    );
    class_methods(
        http,
        &[(
            "localizedStringForStatusCode:",
            super::status_texts::text_for_status as usize,
        )],
    );

    let cache = define_class("NSURLCache", "NSObject", 8);
    class_methods(
        cache,
        &[
            ("sharedURLCache", shared_url_cache as usize),
            ("setSharedURLCache:", set_shared_url_cache as usize),
        ],
    );
    methods(
        cache,
        &[
            ("initWithMemoryCapacity:diskCapacity:diskPath:", url_cache_init as usize),
            (
                "initWithMemoryCapacity:diskCapacity:directoryURL:",
                url_cache_init as usize,
            ),
            ("memoryCapacity", url_cache_memory as usize),
            ("diskCapacity", url_cache_disk as usize),
            ("setMemoryCapacity:", url_cache_set_memory as usize),
            ("setDiskCapacity:", url_cache_set_disk as usize),
            ("currentMemoryUsage", url_cache_usage as usize),
            ("currentDiskUsage", url_cache_usage as usize),
            ("removeAllCachedResponses", return_nothing as usize),
        ],
    );

    let challenge = define_class("NSURLAuthenticationChallenge", "NSObject", 8);
    methods(
        challenge,
        &[
            (
                "initWithProtectionSpace:proposedCredential:previousFailureCount:failureResponse:error:sender:",
                challenge_init as usize,
            ),
            ("protectionSpace", challenge_space as usize),
            ("proposedCredential", challenge_proposed as usize),
            ("previousFailureCount", challenge_failures as usize),
            ("failureResponse", challenge_response as usize),
            ("error", challenge_error as usize),
            ("sender", challenge_sender as usize),
        ],
    );
}

fn object_of(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn keep_copy(this: Id, key: &'static str, value: Id) {
    let copied = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_copy(this, key, value, copied);
}

extern "C" fn response_init(this: Id, _selector: Sel, url: Id, mime: Id, length: isize, encoding: Id) -> Id {
    keep_copy(this, "URL", url);
    keep_copy(this, "MIMEType", mime);
    keep_copy(this, "textEncodingName", encoding);
    property_set(this, "expectedContentLength", length as u64);
    this
}

extern "C" fn response_url(this: Id, _selector: Sel) -> Id {
    object_of(this, "URL")
}

extern "C" fn response_mime_type(this: Id, _selector: Sel) -> Id {
    object_of(this, "MIMEType")
}

extern "C" fn response_text_encoding(this: Id, _selector: Sel) -> Id {
    object_of(this, "textEncodingName")
}

/// Returns `NSURLResponseUnknownLength` (`-1`) unless a length was given.
extern "C" fn response_expected_length(this: Id, _selector: Sel) -> i64 {
    property_get(this, "expectedContentLength").map_or(UNKNOWN_CONTENT_LENGTH, |value| value as i64)
}

extern "C" fn response_suggested_filename(this: Id, _selector: Sel) -> Id {
    let url = object_of(this, "URL");
    let name = if url == 0 {
        String::new()
    } else {
        string::get(runtime::send(url, "lastPathComponent", &[]))
    };
    string::make(if name.is_empty() || name == "/" {
        "Unknown"
    } else {
        &name
    })
}

/// Initializes an HTTP response, extracting MIME type, charset, and content length from headers.
extern "C" fn http_response_init(this: Id, _selector: Sel, url: Id, status: isize, _version: Id, headers: Id) -> Id {
    keep_copy(this, "URL", url);
    property_set(this, "statusCode", status as u64);
    let given = headers;
    let headers = if given == 0 {
        collections::dictionary_from(&[])
    } else {
        runtime::send(given, "copy", &[])
    };
    property_set_copy(this, "allHeaderFields", given, headers);
    let content_type = collections::dictionary_pairs(headers)
        .into_iter()
        .find(|(key, _)| string::get(*key).eq_ignore_ascii_case("Content-Type"))
        .map(|(_, value)| string::get(value));
    if let Some(content_type) = content_type {
        let mut parts = content_type.split(';');
        let mime = parts.next().unwrap_or("").trim().to_string();
        property_set_object(this, "MIMEType", string::hand_out(&mime));
        let charset = parts.find_map(|part| {
            part.trim()
                .strip_prefix("charset=")
                .map(|value| value.trim_matches('"').to_string())
        });
        if let Some(charset) = charset {
            property_set_object(this, "textEncodingName", string::hand_out(&charset));
        }
    }
    if let Some(length) = collections::dictionary_pairs(headers)
        .into_iter()
        .find(|(key, _)| string::get(*key).eq_ignore_ascii_case("Content-Length"))
        .and_then(|(_, value)| string::get(value).trim().parse::<i64>().ok())
    {
        property_set(this, "expectedContentLength", length as u64);
    }
    this
}

extern "C" fn http_status(this: Id, _selector: Sel) -> isize {
    property_get(this, "statusCode").unwrap_or(0) as isize
}

extern "C" fn http_all_headers(this: Id, _selector: Sel) -> Id {
    match object_of(this, "allHeaderFields") {
        0 => collections::dictionary_from(&[]),
        headers => headers,
    }
}

extern "C" fn challenge_init(
    this: Id,
    _selector: Sel,
    space: Id,
    credential: Id,
    failures: isize,
    response: Id,
    error: Id,
    sender: Id,
) -> Id {
    for (key, value) in [
        ("protectionSpace", space),
        ("proposedCredential", credential),
        ("failureResponse", response),
        ("error", error),
        ("sender", sender),
    ] {
        property_set_object(this, key, value);
    }
    property_set(this, "previousFailureCount", failures as u64);
    this
}

extern "C" fn challenge_space(this: Id, _selector: Sel) -> Id {
    object_of(this, "protectionSpace")
}

extern "C" fn challenge_proposed(this: Id, _selector: Sel) -> Id {
    object_of(this, "proposedCredential")
}

extern "C" fn challenge_response(this: Id, _selector: Sel) -> Id {
    object_of(this, "failureResponse")
}

extern "C" fn challenge_error(this: Id, _selector: Sel) -> Id {
    object_of(this, "error")
}

extern "C" fn challenge_sender(this: Id, _selector: Sel) -> Id {
    object_of(this, "sender")
}

extern "C" fn challenge_failures(this: Id, _selector: Sel) -> isize {
    property_get(this, "previousFailureCount").unwrap_or(0) as isize
}

extern "C" fn shared_url_cache(class: Class, _selector: Sel) -> Id {
    let mut shared = SHARED_URL_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if *shared == 0 {
        let cache = runtime::alloc_instance(class);
        *shared = url_cache_init(cache, 0, DEFAULT_CACHE_MEMORY_BYTES, DEFAULT_CACHE_DISK_BYTES, 0);
    }
    *shared
}

extern "C" fn set_shared_url_cache(_class: Class, _selector: Sel, cache: Id) {
    if cache != 0 {
        runtime::send(cache, "retain", &[]);
    }
    let old = std::mem::replace(
        &mut *SHARED_URL_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        cache,
    );
    if old != 0 {
        runtime::send(old, "release", &[]);
    }
}

extern "C" fn url_cache_init(this: Id, _selector: Sel, memory: usize, disk: usize, _path: Id) -> Id {
    property_set(this, "memoryCapacity", memory as u64);
    property_set(this, "diskCapacity", disk as u64);
    this
}

extern "C" fn url_cache_memory(this: Id, _selector: Sel) -> usize {
    property_get(this, "memoryCapacity").unwrap_or(0) as usize
}

extern "C" fn url_cache_disk(this: Id, _selector: Sel) -> usize {
    property_get(this, "diskCapacity").unwrap_or(0) as usize
}

extern "C" fn url_cache_set_memory(this: Id, _selector: Sel, value: usize) {
    property_set(this, "memoryCapacity", value as u64);
}

extern "C" fn url_cache_set_disk(this: Id, _selector: Sel, value: usize) {
    property_set(this, "diskCapacity", value as u64);
}

extern "C" fn url_cache_usage(_this: Id, _selector: Sel) -> usize {
    0
}
