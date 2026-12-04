//! Offline Apple URL loading stand-ins (`NSURLRequest`, `NSURLConnection`, responses, and cache).
//!
//! Used by `crate::apple::register` to expose Foundation and CFNetwork URL classes. Every network
//! request fails with `NSURLErrorNotConnectedToInternet` (`-1009`), matching an offline iPhone.
//!
//! Main parts, in order: job submodules (`connection`, `escape`, `request`, `response`), companion
//! tests (`web_tests`), and `register`.

mod connection;
mod escape;
mod request;
mod response;

#[cfg(test)]
mod web_tests;

use crate::loader::symbols::Registry;

/// Registers percent-encoding helpers and the offline Foundation URL loading classes.
pub fn register(registry: &mut Registry) {
    escape::register(registry);
    request::register();
    connection::register();
    response::register();
}
