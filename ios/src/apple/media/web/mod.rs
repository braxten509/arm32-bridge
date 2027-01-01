//! Apple URL loading stand-ins (`NSURLRequest`, `NSURLConnection`, `NSURLSession`, and `CFNetwork`).
//!
//! Used by `crate::apple::register` to expose Foundation and CFNetwork URL classes. In `Off` mode
//! every network request fails with `NSURLErrorNotConnectedToInternet` (`-1009`), preserving the
//! offline-by-default iPhone behavior; in `Record` and `Offline` modes requests route through
//! `gamebridge_offline`.
//!
//! Main parts, in order: `CFNetwork` and Foundation submodules, companion tests and the lock tests
//! share over the offline setting, `register`, and shared fetch helpers.

mod cfnetwork;
mod connection;
mod connection_schedule;
mod conversation;
mod cookie_lines;
mod cookies_and_cache;
mod escape;
mod film_fetch;
mod ftp_stream;
mod http_authentication;
mod http_message;
mod local_address;
mod net_service;
pub mod network_constants;
mod network_diagnostics;
mod network_host;
mod network_service_discovery;
mod network_services;
mod protection_space;
mod proxy_support;
mod redirects;
mod request;
mod response;
mod service_text_records;
mod session;
pub mod session_control;
mod session_delivery;
#[cfg(not(target_os = "android"))]
mod session_host_http;
mod session_live;
mod session_metrics;
mod session_pieces;
mod session_progress;
mod session_resume;
mod session_settings;
mod session_stream;
mod session_stream_body;
pub mod session_transfer;
mod session_upload;
mod socket_pair_connect;
mod socket_pair_io;
mod socket_pair_tls;
mod socket_stream;
mod status_texts;
mod stream_methods;
mod stream_task;
mod transport;
mod url_cache_entries;
mod url_protocol;

#[cfg(feature = "own_tests")]
mod network_tests;
#[cfg(feature = "own_tests")]
mod web_tests;

pub use conversation::CredentialsMode;
pub(crate) use film_fetch::fetch_film;
pub use network_constants::CFStreamError;
pub use session_pieces::cleanup_stale_temp_files;
pub use transport::build_ns_http_response;

use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Registers percent-encoding helpers, full `CFNetwork` C APIs, and Foundation URL classes.
pub fn register(registry: &mut Registry) {
    escape::register(registry);
    network_constants::register(registry);
    http_message::register(registry);
    http_authentication::register(registry);
    cfnetwork::register(registry);
    socket_stream::register(registry);
    ftp_stream::register(registry);
    network_host::register(registry);
    network_diagnostics::register(registry);
    proxy_support::register(registry);
    network_services::register(registry);
    network_service_discovery::register(registry);
    net_service::register();
    request::register();
    connection::register();
    session::register();
    session_metrics::register();
    session_progress::register();
    session_settings::register();
    stream_task::register();
    response::register();
    cookies_and_cache::register();
    url_protocol::register();
    protection_space::register();
}

/// Fetches a GET URL string through the shared offline engine (used by `NSData`).
pub fn fetch_url_bytes(url_text: &str) -> Option<Vec<u8>> {
    transport::fetch_url_bytes(url_text)
}

/// Fetches an `NSURLRequest` object through the shared offline engine (used by `UIWebView`/`WKWebView`).
pub fn fetch_request_object(request_object: Id) -> Option<(Id, gamebridge_offline::Response)> {
    transport::fetch_request_object(request_object)
}

/// Fetches an `NSURLRequest` using an isolated cookie storage and fetch credentials policy across redirects.
pub fn fetch_request_with_cookies(
    request_object: Id,
    storage: Id,
    credentials: CredentialsMode,
    page_origin: Option<&str>,
) -> Option<(Id, gamebridge_offline::Response)> {
    transport::fetch_request_with_cookies(request_object, storage, credentials, page_origin)
}

/// Clears and drops all cookies stored for a private `NSHTTPCookieStorage` instance.
pub fn forget_cookie_storage(storage: Id) {
    cookies_and_cache::forget_storage(storage);
}
