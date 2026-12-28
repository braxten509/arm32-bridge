//! Unit tests for Phase 4C Foundation classes and Phase 4B Codex review fixes.
//!
//! Run by `cargo test` as a companion module of `apple::core_data::foundation`. Exercises
//! `NSInvocationOperation`, `NSHTTPCookie` and `NSHTTPCookieStorage`, `NSCachedURLResponse` and
//! `NSURLCache`, `NSURLProtocol`, `NSUbiquitousKeyValueStore`, `NSFileVersion`, and
//! `NSMetadataQuery`.
//!
//! Also exercises the Phase 4B review fixes: `copy_tree` cycle rejection, `replaceItemAtURL:`
//! rollback when the replacement is missing, `mutableString` mutability, retained attribute
//! values, and self-assigning stream properties.

use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

fn setup() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(crate::loader::run::setup);
}

#[own_test]
fn invocation_operation_and_offline_networking_classes_work() {
    setup();
    let sample = string::make("hello");
    let operation = runtime::send(
        runtime::send(runtime::class_named("NSInvocationOperation"), "alloc", &[]),
        "initWithTarget:selector:object:",
        &[sample, runtime::sel("uppercaseString"), 0],
    );
    assert_ne!(operation, 0);
    runtime::send(operation, "start", &[]);
    let result = runtime::send(operation, "result", &[]);
    assert_eq!(string::get(result), "HELLO");

    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::make("https://cloud-checks.test/api/items")],
    );
    let headers = collections::dictionary_from(&[(
        string::make("Set-Cookie"),
        string::make("session=abc123; Path=/api; Secure; HttpOnly"),
    )]);
    let parsed = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "cookiesWithResponseHeaderFields:forURL:",
        &[headers, url],
    );
    assert_eq!(collections::array_items(parsed).len(), 1);
    let cookie = collections::array_items(parsed)[0];
    assert_eq!(string::get(runtime::send(cookie, "name", &[])), "session");
    assert_eq!(string::get(runtime::send(cookie, "value", &[])), "abc123");
    assert_ne!(runtime::send(cookie, "isSecure", &[]) & 0xFF, 0);

    let storage = runtime::send(
        runtime::class_named("NSHTTPCookieStorage"),
        "sharedHTTPCookieStorage",
        &[],
    );
    runtime::send(storage, "setCookie:", &[cookie]);
    let matching = runtime::send(storage, "cookiesForURL:", &[url]);
    assert_eq!(collections::array_items(matching).len(), 1);
    let request_headers = runtime::send(
        runtime::class_named("NSHTTPCookie"),
        "requestHeaderFieldsWithCookies:",
        &[matching],
    );
    assert_eq!(
        string::get(collections::dictionary_get(request_headers, string::make("Cookie"))),
        "session=abc123"
    );
    runtime::send(storage, "deleteCookie:", &[cookie]);
    assert_eq!(
        collections::array_items(runtime::send(storage, "cookiesForURL:", &[url])).len(),
        0
    );

    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    let response = runtime::send(
        runtime::send(runtime::class_named("NSURLResponse"), "alloc", &[]),
        "initWithURL:MIMEType:expectedContentLength:textEncodingName:",
        &[url, string::make("text/plain"), 4, string::make("utf-8")],
    );
    let cached = runtime::send(
        runtime::send(runtime::class_named("NSCachedURLResponse"), "alloc", &[]),
        "initWithResponse:data:",
        &[response, data::make(b"pong")],
    );
    let cache = runtime::send(runtime::class_named("NSURLCache"), "sharedURLCache", &[]);
    runtime::send(cache, "storeCachedResponse:forRequest:", &[cached, request]);
    assert_eq!(runtime::send(cache, "cachedResponseForRequest:", &[request]), cached);
    assert!(runtime::send(cache, "currentMemoryUsage", &[]) >= 4);
    runtime::send(cache, "removeCachedResponseForRequest:", &[request]);
    assert_eq!(runtime::send(cache, "cachedResponseForRequest:", &[request]), 0);

    runtime::send(
        runtime::class_named("NSURLProtocol"),
        "setProperty:forKey:inRequest:",
        &[string::make("yes"), string::make("handled"), request],
    );
    let tag = runtime::send(
        runtime::class_named("NSURLProtocol"),
        "propertyForKey:inRequest:",
        &[string::make("handled"), request],
    );
    assert_eq!(string::get(tag), "yes");
}

#[own_test]
fn ubiquitous_store_file_version_and_metadata_query_work_offline() {
    setup();
    let store = runtime::send(runtime::class_named("NSUbiquitousKeyValueStore"), "defaultStore", &[]);
    runtime::send(
        store,
        "setString:forKey:",
        &[string::make("gold"), string::make("tier")],
    );
    runtime::send(store, "setLongLong:forKey:", &[42, string::make("score")]);
    runtime::send(store, "setBool:forKey:", &[1, string::make("unlocked")]);
    assert_eq!(
        string::get(runtime::send(store, "stringForKey:", &[string::make("tier")])),
        "gold"
    );
    assert_eq!(
        runtime::send(store, "longLongForKey:", &[string::make("score")]) as i64,
        42
    );
    assert_ne!(
        runtime::send(store, "boolForKey:", &[string::make("unlocked")]) & 0xFF,
        0
    );
    assert_ne!(runtime::send(store, "synchronize", &[]) & 0xFF, 0);

    let folder = std::env::temp_dir().join(format!("arm32_bridge_phase4c_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let file_path = folder.join("save.dat");
    std::fs::write(&file_path, b"state").unwrap();
    let file_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&file_path.to_string_lossy())],
    );
    let version = runtime::send(
        runtime::class_named("NSFileVersion"),
        "currentVersionOfItemAtURL:",
        &[file_url],
    );
    assert_ne!(version, 0);
    assert_eq!(string::get(runtime::send(version, "localizedName", &[])), "save.dat");
    assert_eq!(runtime::send(version, "isConflict", &[]) & 0xFF, 0);
    let conflicts = runtime::send(
        runtime::class_named("NSFileVersion"),
        "unresolvedConflictVersionsOfItemAtURL:",
        &[file_url],
    );
    assert_eq!(collections::array_items(conflicts).len(), 0);

    let query = runtime::send(
        runtime::send(runtime::class_named("NSMetadataQuery"), "alloc", &[]),
        "init",
        &[],
    );
    assert_eq!(runtime::send(query, "startQuery", &[]) & 0xFF, 0);
    let everything = runtime::send(runtime::class_named("NSPredicate"), "predicateWithValue:", &[1]);
    runtime::send(query, "setPredicate:", &[everything]);
    assert_ne!(runtime::send(query, "startQuery", &[]) & 0xFF, 0);
    assert_ne!(runtime::send(query, "isStarted", &[]) & 0xFF, 0);
    run_loop::run_main_loop_briefly();
    assert_eq!(runtime::send(query, "isGathering", &[]) & 0xFF, 0);
    assert_eq!(runtime::send(query, "resultCount", &[]), 0);
    runtime::send(query, "stopQuery", &[]);
    assert_ne!(runtime::send(query, "isStopped", &[]) & 0xFF, 0);

    let _ = std::fs::remove_dir_all(&folder);
}

#[own_test]
fn review_regressions_copy_cycle_replace_rollback_and_attributed_retains() {
    setup();
    let folder = std::env::temp_dir().join(format!("arm32_bridge_rev4b_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(folder.join("keep")).unwrap();
    std::fs::write(folder.join("keep/data.txt"), b"important").unwrap();

    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    let source = string::make(&folder.to_string_lossy());
    let nested = string::make(&folder.join("inside").to_string_lossy());
    assert_eq!(
        runtime::send(manager, "copyItemAtPath:toPath:error:", &[source, nested, 0]) & 0xFF,
        0
    );

    let original_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&folder.join("keep").to_string_lossy())],
    );
    let missing_url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&folder.join("does-not-exist").to_string_lossy())],
    );
    assert_eq!(
        runtime::send(
            manager,
            "replaceItemAtURL:withItemAtURL:backupItemName:options:resultingItemURL:error:",
            &[original_url, missing_url, 0, 0, 0, 0],
        ) & 0xFF,
        0
    );
    assert!(folder.join("keep/data.txt").exists());

    let value_data: Id = data::make(b"retained-attr");
    let attributed = runtime::send(
        runtime::send(runtime::class_named("NSMutableAttributedString"), "alloc", &[]),
        "initWithString:",
        &[string::make("hi")],
    );
    let key = string::make("CustomBlob");
    runtime::send(attributed, "addAttribute:value:range:", &[key, value_data, 0, 2]);
    counted::release(value_data);
    let fetched = runtime::send(attributed, "attribute:atIndex:effectiveRange:", &[key, 0, 0]);
    assert_eq!(data::bytes(fetched), b"retained-attr");
    let mutable_view = runtime::send(attributed, "mutableString", &[]);
    runtime::send(mutable_view, "appendString:", &[string::make("!")]);
    assert_eq!(string::get(runtime::send(attributed, "string", &[])), "hi!");

    let stream = runtime::send(runtime::class_named("NSOutputStream"), "outputStreamToMemory", &[]);
    let property_value = data::make(b"same");
    let property_key = string::make("CustomProp");
    runtime::send(stream, "setProperty:forKey:", &[property_value, property_key]);
    counted::release(property_value);
    let borrowed = runtime::send(stream, "propertyForKey:", &[property_key]);
    assert_ne!(
        runtime::send(stream, "setProperty:forKey:", &[borrowed, property_key]) & 0xFF,
        0
    );
    assert_eq!(
        data::bytes(runtime::send(stream, "propertyForKey:", &[property_key])),
        b"same"
    );

    let _ = std::fs::remove_dir_all(&folder);
}
