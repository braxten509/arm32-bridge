//! Extended Foundation file-manager, URL, cookie, cache, credential, protocol, and session methods.
//!
//! Used by `super::foundation_extras::register` so file relationships, alias resolution,
//! task-scoped URL caches and credential stores, and resume-data uploads work cleanly.
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, done_blocks, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, `register`, and the file/URL/networking Objective-C handlers.

use std::path::Path;

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const FEATURE_UNSUPPORTED: isize = 3328;
const FILE_NOT_FOUND: isize = 4;
const RELATIONSHIP_CONTAINS: isize = 0;
const RELATIONSHIP_SAME: isize = 1;
const RELATIONSHIP_OTHER: isize = 2;

/// Registers extended Foundation file-manager, URL, cache, credential, and session methods.
pub(super) fn register() {
    let manager = runtime::class_named("NSFileManager");
    if manager != 0 {
        methods(
            manager,
            &[
                (
                    "getRelationship:ofDirectory:inDomain:toItemAtURL:error:",
                    manager_get_relationship as usize,
                ),
                ("linkPath:toPath:handler:", manager_link_legacy as usize),
                (
                    "getFileProviderServicesForItemAtURL:completionHandler:",
                    manager_provider_services as usize,
                ),
                (
                    "fetchLatestRemoteVersionOfItemAtURL:completionHandler:",
                    manager_remote_version as usize,
                ),
                (
                    "pauseSyncForUbiquitousItemAtURL:completionHandler:",
                    manager_sync_unsupported as usize,
                ),
                (
                    "resumeSyncForUbiquitousItemAtURL:withBehavior:completionHandler:",
                    manager_sync_resume_unsupported as usize,
                ),
                (
                    "uploadLocalVersionOfUbiquitousItemAtURL:withConflictResolutionPolicy:completionHandler:",
                    manager_sync_resume_unsupported as usize,
                ),
            ],
        );
    }

    let url = runtime::class_named("NSURL");
    if url != 0 {
        class_methods(
            url,
            &[(
                "URLByResolvingAliasFileAtURL:options:error:",
                url_resolve_alias as usize,
            )],
        );
        methods(
            url,
            &[
                (
                    "getPromisedItemResourceValue:forKey:error:",
                    url_get_promised_value as usize,
                ),
                ("URLHandleUsingCache:", url_handle as usize),
                ("resourceDataUsingCache:", url_resource_data as usize),
                (
                    "loadResourceDataNotifyingClient:usingCache:",
                    url_load_resource as usize,
                ),
                ("setResourceData:", url_set_resource_data as usize),
            ],
        );
    }

    let cookie = runtime::class_named("NSHTTPCookie");
    if cookie != 0 {
        methods(cookie, &[("sameSitePolicy", cookie_same_site as usize)]);
    }

    let cache = runtime::class_named("NSURLCache");
    if cache != 0 {
        methods(
            cache,
            &[
                ("storeCachedResponse:forDataTask:", cache_store_for_task as usize),
                (
                    "getCachedResponseForDataTask:completionHandler:",
                    cache_get_for_task as usize,
                ),
                ("removeCachedResponseForDataTask:", cache_remove_for_task as usize),
                ("removeCachedResponsesSinceDate:", cache_remove_since as usize),
            ],
        );
    }

    let credential_storage = runtime::class_named("NSURLCredentialStorage");
    if credential_storage != 0 {
        methods(
            credential_storage,
            &[
                ("setCredential:forProtectionSpace:task:", cred_set_for_task as usize),
                (
                    "setDefaultCredential:forProtectionSpace:task:",
                    cred_set_default_for_task as usize,
                ),
                (
                    "removeCredential:forProtectionSpace:options:task:",
                    cred_remove_for_task as usize,
                ),
            ],
        );
    }

    let protocol = runtime::class_named("NSURLProtocol");
    if protocol != 0 {
        class_methods(protocol, &[("canInitWithTask:", protocol_can_init_task as usize)]);
        methods(
            protocol,
            &[("initWithTask:cachedResponse:client:", protocol_init_task as usize)],
        );
    }

    let session = runtime::class_named("NSURLSession");
    if session != 0 {
        methods(
            session,
            &[
                ("uploadTaskWithResumeData:", session_upload_resume as usize),
                (
                    "uploadTaskWithResumeData:completionHandler:",
                    session_upload_resume_handler as usize,
                ),
            ],
        );
    }

    let metrics = runtime::class_named("NSURLSessionTaskTransactionMetrics");
    if metrics != 0 {
        methods(metrics, &[("earlyDataStatus", return_zero as usize)]);
    }
}

extern "C" fn return_zero(_this: Id, _: Sel) -> isize {
    0
}

// ----- NSFileManager & URLs -----

extern "C" fn manager_get_relationship(
    this: Id,
    _: Sel,
    out_relationship: *mut isize,
    directory: usize,
    domain: usize,
    item_url: Id,
    error_out: *mut Id,
) -> bool {
    let directory_url = runtime::send(
        this,
        "URLForDirectory:inDomain:appropriateForURL:create:error:",
        &[directory, domain, item_url, 0, error_out as usize],
    );
    if directory_url == 0 || item_url == 0 {
        return false;
    }
    let directory_path = string::get(runtime::send(directory_url, "path", &[]));
    let item_path = string::get(runtime::send(item_url, "path", &[]));
    let directory_canonical = std::fs::canonicalize(&directory_path).unwrap_or_else(|_| directory_path.into());
    let item_canonical = std::fs::canonicalize(&item_path).unwrap_or_else(|_| item_path.into());
    let relation = if item_canonical == directory_canonical {
        RELATIONSHIP_SAME
    } else if item_canonical.starts_with(&directory_canonical) {
        RELATIONSHIP_CONTAINS
    } else {
        RELATIONSHIP_OTHER
    };
    if !out_relationship.is_null() {
        unsafe { *out_relationship = relation };
    }
    true
}

extern "C" fn manager_link_legacy(this: Id, _: Sel, source: Id, destination: Id, _handler: Id) -> bool {
    runtime::send(this, "linkItemAtPath:toPath:error:", &[source, destination, 0]) & 0xFF != 0
}

extern "C" fn manager_provider_services(_this: Id, _: Sel, _url: Id, handler: usize) {
    let empty = collections::dictionary_from(&[]);
    counted::keep(empty);
    done_blocks::tell_words(handler, [empty, 0, 0], vec![empty]);
}

extern "C" fn manager_remote_version(_this: Id, _: Sel, _url: Id, handler: usize) {
    let error = extras::error(
        "NSCocoaErrorDomain",
        FEATURE_UNSUPPORTED,
        "Remote versions are not available.",
    );
    done_blocks::tell_words(handler, [0, error, 0], vec![error]);
}

extern "C" fn manager_sync_unsupported(_this: Id, _: Sel, _url: Id, handler: usize) {
    let error = extras::error(
        "NSCocoaErrorDomain",
        FEATURE_UNSUPPORTED,
        "Ubiquitous sync control is not supported.",
    );
    done_blocks::tell_words(handler, [error, 0, 0], vec![error]);
}

extern "C" fn manager_sync_resume_unsupported(_this: Id, _: Sel, _url: Id, _mode: usize, handler: usize) {
    manager_sync_unsupported(0, 0, 0, handler);
}

extern "C" fn url_resolve_alias(class: Class, _: Sel, url: Id, _options: usize, error_out: *mut Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    match std::fs::canonicalize(&path) {
        Ok(resolved) => runtime::send(
            class,
            "fileURLWithPath:",
            &[string::hand_out(&resolved.to_string_lossy())],
        ),
        Err(_) => {
            if !error_out.is_null() {
                let error = extras::error(
                    "NSCocoaErrorDomain",
                    FILE_NOT_FOUND,
                    "The alias file could not be resolved.",
                );
                unsafe { *error_out = error };
            }
            0
        }
    }
}

extern "C" fn url_get_promised_value(this: Id, _: Sel, value_out: *mut Id, key: Id, error_out: *mut Id) -> bool {
    runtime::send(
        this,
        "getResourceValue:forKey:error:",
        &[value_out as usize, key, error_out as usize],
    ) & 0xFF
        != 0
}

extern "C" fn url_handle(_this: Id, _: Sel, _should_use_cache: bool) -> Id {
    0
}

extern "C" fn url_resource_data(this: Id, _: Sel, _should_use_cache: bool) -> Id {
    if runtime::send(this, "isFileURL", &[]) & 0xFF == 0 {
        return 0;
    }
    let path = string::get(runtime::send(this, "path", &[]));
    match std::fs::read(&path) {
        Ok(bytes) => counted::autorelease(data::make(&bytes)),
        Err(_) => 0,
    }
}

extern "C" fn url_load_resource(this: Id, _: Sel, client: Id, should_use_cache: bool) {
    let bytes = url_resource_data(this, 0, should_use_cache);
    if client == 0 {
        return;
    }
    if bytes != 0 {
        if runtime::responds(client, "URL:resourceDataDidBecomeAvailable:") {
            runtime::send(client, "URL:resourceDataDidBecomeAvailable:", &[this, bytes]);
        }
        if runtime::responds(client, "URLResourceDidFinishLoading:") {
            runtime::send(client, "URLResourceDidFinishLoading:", &[this]);
        }
    } else if runtime::responds(client, "URL:resourceDidFailLoadingWithReason:") {
        let reason = string::hand_out("Resource could not be read.");
        runtime::send(client, "URL:resourceDidFailLoadingWithReason:", &[this, reason]);
    }
}

extern "C" fn url_set_resource_data(this: Id, _: Sel, raw_data: Id) -> bool {
    if raw_data == 0 || runtime::send(this, "isFileURL", &[]) & 0xFF == 0 {
        return false;
    }
    let path = string::get(runtime::send(this, "path", &[]));
    std::fs::write(Path::new(&path), data::bytes(raw_data)).is_ok()
}

extern "C" fn cookie_same_site(this: Id, _: Sel) -> Id {
    let props = runtime::send(this, "properties", &[]);
    if props == 0 {
        return 0;
    }
    runtime::send(props, "objectForKey:", &[string::hand_out("SameSite")])
}

extern "C" fn cache_store_for_task(this: Id, _: Sel, response: Id, task: Id) {
    let request = if task == 0 {
        0
    } else {
        runtime::send(task, "currentRequest", &[])
    };
    if request != 0 {
        runtime::send(this, "storeCachedResponse:forRequest:", &[response, request]);
    }
}

extern "C" fn cache_get_for_task(this: Id, _: Sel, task: Id, handler: usize) {
    let request = if task == 0 {
        0
    } else {
        runtime::send(task, "currentRequest", &[])
    };
    let response = if request == 0 {
        0
    } else {
        runtime::send(this, "cachedResponseForRequest:", &[request])
    };
    if response != 0 {
        counted::keep(response);
        done_blocks::tell_words(handler, [response, 0, 0], vec![response]);
    } else {
        done_blocks::tell_words(handler, [0; 3], Vec::new());
    }
}

extern "C" fn cache_remove_for_task(this: Id, _: Sel, task: Id) {
    let request = if task == 0 {
        0
    } else {
        runtime::send(task, "currentRequest", &[])
    };
    if request != 0 {
        runtime::send(this, "removeCachedResponseForRequest:", &[request]);
    }
}

extern "C" fn cache_remove_since(this: Id, _: Sel, _date: Id) {
    runtime::send(this, "removeAllCachedResponses", &[]);
}

extern "C" fn cred_set_for_task(this: Id, _: Sel, credential: Id, space: Id, _task: Id) {
    runtime::send(this, "setCredential:forProtectionSpace:", &[credential, space]);
}

extern "C" fn cred_set_default_for_task(this: Id, _: Sel, credential: Id, space: Id, _task: Id) {
    runtime::send(this, "setDefaultCredential:forProtectionSpace:", &[credential, space]);
}

extern "C" fn cred_remove_for_task(this: Id, _: Sel, credential: Id, space: Id, _options: Id, _task: Id) {
    runtime::send(this, "removeCredential:forProtectionSpace:", &[credential, space]);
}

extern "C" fn protocol_can_init_task(class: Class, _: Sel, task: Id) -> bool {
    let request = if task == 0 {
        0
    } else {
        runtime::send(task, "currentRequest", &[])
    };
    request != 0 && runtime::send(class, "canInitWithRequest:", &[request]) & 0xFF != 0
}

extern "C" fn protocol_init_task(this: Id, _: Sel, task: Id, cached: Id, client: Id) -> Id {
    let request = if task == 0 {
        0
    } else {
        runtime::send(task, "currentRequest", &[])
    };
    runtime::send(
        this,
        "initWithRequest:cachedResponse:client:",
        &[request, cached, client],
    )
}

extern "C" fn session_upload_resume(this: Id, _: Sel, resume_data: Id) -> Id {
    runtime::send(this, "downloadTaskWithResumeData:", &[resume_data])
}

extern "C" fn session_upload_resume_handler(this: Id, _: Sel, resume_data: Id, handler: usize) -> Id {
    runtime::send(
        this,
        "downloadTaskWithResumeData:completionHandler:",
        &[resume_data, handler],
    )
}
