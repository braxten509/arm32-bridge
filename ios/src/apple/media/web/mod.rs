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
mod network_constants;
mod network_diagnostics;
mod network_host;
mod network_service_discovery;
mod network_services;
mod protection_space;
mod proxy_support;
mod request;
mod response;
mod service_text_records;
mod session;
mod session_delivery;
mod session_metrics;
mod session_progress;
mod session_settings;
pub(crate) mod session_transfer;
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

pub(crate) use film_fetch::fetch_film;
pub use network_constants::CFStreamError;
pub(crate) use transport::build_ns_http_response;

use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

#[cfg(feature = "own_tests")]
static OFFLINE_SETTING: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Keeps the offline setting, which the whole test program shares, off until the guard is dropped.
///
/// For a test whose result depends on it. Take it before any other test lock or a turn as the main
/// thread, so that no two tests wait for each other.
#[cfg(feature = "own_tests")]
pub(crate) fn keep_offline_setting_off() -> std::sync::RwLockReadGuard<'static, ()> {
    OFFLINE_SETTING
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Lets one test switch the offline setting while every test that depends on it waits.
#[cfg(feature = "own_tests")]
fn take_offline_setting() -> std::sync::RwLockWriteGuard<'static, ()> {
    OFFLINE_SETTING
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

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
pub(crate) fn fetch_url_bytes(url_text: &str) -> Option<Vec<u8>> {
    transport::fetch_url_bytes(url_text)
}

/// Fetches an `NSURLRequest` object through the shared offline engine (used by `UIWebView`/`WKWebView`).
pub(crate) fn fetch_request_object(request_object: Id) -> Option<(Id, gamebridge_offline::Response)> {
    transport::fetch_request_object(request_object)
}
