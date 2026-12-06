//! Apple URL loading stand-ins (`NSURLRequest`, `NSURLConnection`, `NSURLSession`, and `CFNetwork`).
//!
//! Used by `crate::apple::register` to expose Foundation and CFNetwork URL classes. In `Off` mode
//! every network request fails with `NSURLErrorNotConnectedToInternet` (`-1009`), preserving the
//! offline-by-default iPhone behavior; in `Record` and `Offline` modes requests route through
//! `gamebridge_offline`.
//!
//! Main parts, in order: submodules (`cfnetwork`, `connection`, `escape`, `request`, `response`,
//! `session`, `transport`), companion tests (`web_tests`), `register`, and shared fetch helpers.

mod cfnetwork;
mod connection;
mod escape;
mod request;
mod response;
mod session;
mod transport;

#[cfg(test)]
mod web_tests;

use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// Registers percent-encoding helpers, `CFNetwork` HTTP streams, and Foundation URL classes.
pub fn register(registry: &mut Registry) {
    escape::register(registry);
    cfnetwork::register(registry);
    request::register();
    connection::register();
    session::register();
    response::register();
}

/// Fetches a GET URL string through the shared offline engine (used by `NSData`).
pub(crate) fn fetch_url_bytes(url_text: &str) -> Option<Vec<u8>> {
    transport::fetch_url_bytes(url_text)
}

/// Fetches an `NSURLRequest` object through the shared offline engine (used by `UIWebView`/`WKWebView`).
pub(crate) fn fetch_request_object(request_object: Id) -> Option<(Id, gamebridge_offline::Response)> {
    transport::fetch_request_object(request_object)
}
