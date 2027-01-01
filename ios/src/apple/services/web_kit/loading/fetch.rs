//! Getting the content of a load in a `WKWebView`: the app's own, a file or a server's answer.
//!
//! Used by `super` between the delegate's two questions. Uses `web_kit::{content_rules, cookies, proxies,
//! scheme_tasks}` and `screens::web_pages` for the files a page may read.
//!
//! Main parts, in order: `plain_response`, `obtain`, and asking a server.

use std::sync::Arc;

use super::super::{address_of, content_rules, cookies, scheme_tasks, text, url_of, Kept};
use super::{
    ask_action, fail, kind_of_name, respond, Answer, Load, Source, BLOCKED, URL_NOT_CONNECTED, URL_NOT_FOUND,
    URL_NO_PERMISSIONS, URL_UNSUPPORTED,
};
use crate::apple::core_data::string;
use crate::apple::screens::controls::{later, tell};
use crate::apple::screens::web_pages;
use crate::apple::shared::object::changing;
use crate::apple::shared::properties::property_set_held;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id};

/// An `NSURLResponse` for content that came from no server.
fn plain_response(url: Id, kind: &str, length: usize) -> Id {
    let response = runtime::send(runtime::class_named("NSURLResponse"), "alloc", &[]);
    let response = runtime::send(
        response,
        "initWithURL:MIMEType:expectedContentLength:textEncodingName:",
        &[url, text(kind), length, text("utf-8")],
    );
    counted::autorelease(response)
}

/// Gets the content of a load from its source.
pub(super) fn obtain(mut load: Load) {
    let url = runtime::send(load.request, "URL", &[]);
    match std::mem::replace(&mut load.source, Source::Request) {
        Source::Own { bytes, kind } => {
            let response = plain_response(url, &kind, bytes.len());
            load.source = Source::Own {
                bytes: bytes.clone(),
                kind,
            };
            respond(load, Answer { response, bytes });
        }
        Source::Simulated { response, bytes } => respond(load, Answer { response, bytes }),
        Source::Request => {
            let address = address_of(url);
            let verdict = content_rules::judge(load.view, &address, "document");
            if verdict.blocked {
                return fail(
                    load,
                    "WebKitErrorDomain",
                    BLOCKED,
                    "The URL was blocked by a content blocker",
                );
            }
            let address = match address.strip_prefix("http:") {
                Some(rest) if verdict.secure => {
                    let secure = format!("https:{rest}");
                    let request = runtime::send(load.request, "mutableCopy", &[]);
                    runtime::send(request, "setURL:", &[url_of(&secure)]);
                    load.take_request(request);
                    counted::release(request);
                    secure
                }
                _ => address,
            };
            let url = runtime::send(load.request, "URL", &[]);
            let scheme = address.split(':').next().unwrap_or("").to_ascii_lowercase();
            if scheme_tasks::handler_for(load.view, &scheme) != 0 {
                return scheme_tasks::begin(load);
            }
            match scheme.as_str() {
                "http" | "https" => fetch_from_server(load),
                "file" => {
                    let path = string::get(runtime::send(url, "path", &[]));
                    let access_root = load.file_access_root.as_deref();
                    match web_pages::file_bytes_within(url, access_root) {
                        Some(bytes) => {
                            let response = plain_response(url, kind_of_name(&path), bytes.len());
                            respond(load, Answer { response, bytes });
                        }
                        None => {
                            let outside_scope = std::path::Path::new(&path).exists()
                                && !web_pages::path_is_allowed_within(&path, access_root);
                            let (code, message) = if outside_scope {
                                (
                                    URL_NO_PERMISSIONS,
                                    "The file couldn’t be opened because you don’t have permission to view it.",
                                )
                            } else {
                                (URL_NOT_FOUND, "The file doesn’t exist.")
                            };
                            fail(load, "NSURLErrorDomain", code, message);
                        }
                    }
                }
                "data" => match crate::apple::media::web::fetch_url_bytes(&address) {
                    Some(bytes) => {
                        let kind = address[5..].split([';', ',']).next().unwrap_or("").to_string();
                        let kind = if kind.is_empty() {
                            "text/plain".to_string()
                        } else {
                            kind
                        };
                        let response = plain_response(url, &kind, bytes.len());
                        respond(load, Answer { response, bytes });
                    }
                    None => fail(load, "NSURLErrorDomain", URL_UNSUPPORTED, "unsupported URL"),
                },
                "about" => {
                    let response = plain_response(url, "text/html", 0);
                    respond(
                        load,
                        Answer {
                            response,
                            bytes: Vec::new(),
                        },
                    );
                }
                _ => fail(load, "NSURLErrorDomain", URL_UNSUPPORTED, "unsupported URL"),
            }
        }
    }
}

/// Asks the server on another thread; a redirection is put to the delegate like WebKit does.
fn fetch_from_server(load: Load) {
    let request = cookies::prepared_request(load.view, load.request);
    let configuration = runtime::send(load.view, "configuration", &[]);
    let store = runtime::send(configuration, "websiteDataStore", &[]);
    let cookie_storage = crate::apple::screens::controls::script_content::cookie_storage_of_store(store);
    let kept = Kept::new(&[request, cookie_storage]);
    let proxy = super::super::proxies::for_view(load.view);
    let load = Arc::new(std::sync::Mutex::new(Some(load)));
    done_blocks::run(0, move || {
        let answer = super::super::proxies::fetch(kept.0[0], proxy, kept.0[1]);
        later(move || {
            let _kept = kept;
            let Some(load) = load.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take() else {
                return;
            };
            if !load.is_current() {
                return;
            }
            match answer {
                Some((url, answer)) => arrived(load, url, answer),
                None => fail(
                    load,
                    "NSURLErrorDomain",
                    URL_NOT_CONNECTED,
                    "The Internet connection appears to be offline.",
                ),
            }
        });
    });
}

fn arrived(mut load: Load, url: Id, answer: gamebridge_offline::Response) {
    let (response, bytes) = crate::apple::media::web::build_ns_http_response(url, &answer);
    let response = counted::autorelease(response);
    cookies::keep_from_response(load.view, response);
    let answer_there = Answer { response, bytes };
    let moved_to = answer
        .url
        .filter(|moved| *moved != address_of(runtime::send(load.request, "URL", &[])));
    let Some(moved_to) = moved_to else {
        return respond(load, answer_there);
    };
    let request = runtime::send(load.request, "mutableCopy", &[]);
    runtime::send(request, "setURL:", &[url_of(&moved_to)]);
    load.take_request(request);
    counted::release(request);
    let held = Kept::new(&[answer_there.response]);
    changing(load.view, "URL", || {
        property_set_held(load.view, "request", load.request)
    });
    ask_action(load, move |load| {
        let _held = held;
        tell(
            load.delegate(),
            "webView:didReceiveServerRedirectForProvisionalNavigation:",
            &[load.view, load.navigation],
        );
        if load.is_current() {
            respond(load, answer_there);
        }
    });
}
