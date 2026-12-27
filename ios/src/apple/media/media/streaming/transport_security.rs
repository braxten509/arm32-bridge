//! What a secure film may still load over plain http, as the app's own settings say.
//!
//! An app lists what it allows under `NSAppTransportSecurity` in its Info.plist; without that,
//! nothing of a film that began secure goes over plain http. A key never does.
//!
//! Used by `super::{session, summary, hls_following, segment_decode}`. Uses `NSBundle` and
//! `super::http_source::HttpError`.
//!
//! Main parts, in order: the settings, reading them, and the check of one address.

use std::sync::atomic::{AtomicBool, Ordering};

use super::http_source::{host_of_url, HttpError};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};

/// `NSURLErrorAppTransportSecurityRequiresSecureConnection`.
const REQUIRES_SECURE: isize = -1022;

/// One domain the app names, with what it allows there.
struct Exception {
    domain: String,
    subdomains: bool,
    plain: bool,
}

/// One film's rule for plain http addresses.
#[derive(Default)]
pub(super) struct TransportSecurity {
    /// Something of this film was loaded securely.
    secure: AtomicBool,
    /// The app allows plain http for any server.
    any: bool,
    /// The app allows plain http for servers on the local network.
    local: bool,
    exceptions: Vec<Exception>,
}

impl TransportSecurity {
    /// The running app's settings, for a film at `url`.
    pub(super) fn for_film(url: &str) -> TransportSecurity {
        let security = read_settings();
        security.note(url);
        security
    }

    /// Remembers that `url` was loaded.
    pub(super) fn note(&self, url: &str) {
        if url.get(..6).is_some_and(|start| start.eq_ignore_ascii_case("https:")) {
            self.secure.store(true, Ordering::Relaxed);
        }
    }

    /// Refuses a plain address the app does not allow; `key` is never allowed.
    pub(super) fn check(&self, url: &str, key: bool) -> Result<(), HttpError> {
        let plain = url.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("http:"));
        if !plain || !self.secure.load(Ordering::Relaxed) || (!key && self.allows(&host_of_url(url))) {
            return Ok(());
        }
        Err(HttpError::url_error(
            REQUIRES_SECURE,
            "The resource could not be loaded because it requires a secure connection.",
            url,
        ))
    }

    fn allows(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        // The most exact entry decides.
        let named = self
            .exceptions
            .iter()
            .filter(|exception| {
                host == exception.domain || (exception.subdomains && host.ends_with(&format!(".{}", exception.domain)))
            })
            .max_by_key(|exception| exception.domain.len());
        match named {
            Some(exception) => exception.plain,
            None => self.any || (self.local && is_local(&host)),
        }
    }
}

/// Unqualified names, `.local` names and bare addresses.
fn is_local(host: &str) -> bool {
    !host.contains('.') || host.ends_with(".local") || host.parse::<std::net::IpAddr>().is_ok()
}

fn read_settings() -> TransportSecurity {
    let mut security = TransportSecurity::default();
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]);
    if bundle == 0 {
        return security;
    }
    let key = string::make("NSAppTransportSecurity");
    let settings = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
    crate::apple::shared::counted::release(key);
    if settings == 0 {
        return security;
    }
    let value = |dictionary: Id, name: &str| collections::dictionary_named(dictionary, name);
    let yes = |dictionary: Id, name: &str| {
        let found = value(dictionary, name);
        found != 0 && collections::number_as_f64(found) != 0.0
    };
    let narrower = [
        "NSAllowsArbitraryLoadsForMedia",
        "NSAllowsArbitraryLoadsInWebContent",
        "NSAllowsLocalNetworking",
    ];
    // Any of the narrower keys being there switches the broad one off, as on iOS 10 and later.
    security.any = if narrower.iter().any(|name| value(settings, name) != 0) {
        yes(settings, "NSAllowsArbitraryLoadsForMedia")
    } else {
        yes(settings, "NSAllowsArbitraryLoads")
    };
    security.local = yes(settings, "NSAllowsLocalNetworking");
    for (domain, rules) in collections::dictionary_pairs(value(settings, "NSExceptionDomains")) {
        security.exceptions.push(Exception {
            domain: string::get(domain).to_ascii_lowercase(),
            subdomains: yes(rules, "NSIncludesSubdomains"),
            plain: yes(rules, "NSExceptionAllowsInsecureHTTPLoads")
                || yes(rules, "NSTemporaryExceptionAllowsInsecureHTTPLoads")
                || yes(rules, "NSThirdPartyExceptionAllowsInsecureHTTPLoads"),
        });
    }
    security
}
