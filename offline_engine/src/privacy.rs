//! Privacy, billing, and ad/tracker filtering rules for automatic offline capture and replay.
//!
//! Used by `engine.rs` and `crawler.rs` to ensure Game Bridge never stores passwords, auth tokens,
//! or real-money billing endpoints, and drops ad/analytics noise cleanly offline. Uses
//! `crate::http::Request`.
//!
//! Main parts, in order: ad/tracker host list, billing/auth path and field rules,
//! `is_ad_or_tracker_host()`, and `skip_capture_reason()`.

use crate::http::Request;

/// Ad networks, analytics, attribution, and crash-reporting host suffixes skipped during capture/offline.
const AD_AND_TRACKER_SUFFIXES: &[&str] = &[
    "doubleclick.net",
    "googlesyndication.com",
    "googleadservices.com",
    "google-analytics.com",
    "analytics.google.com",
    "firebase-settings.crashlytics.com",
    "crashlytics.com",
    "crashlyticsreports-pa.googleapis.com",
    "app-measurement.com",
    "admob.com",
    "chartboost.com",
    "tapjoy.com",
    "tapjoyads.com",
    "flurry.com",
    "graph.facebook.com",
    "an.facebook.com",
    "connect.facebook.net",
    "appsflyer.com",
    "appsflyersdk.com",
    "adjust.com",
    "adjust.io",
    "unityads.unity3d.com",
    "cdp.cloud.unity3d.com",
    "config.uca.cloud.unity3d.com",
    "applovin.com",
    "applvn.com",
    "vungle.com",
    "ironsrc.com",
    "supersonicads.com",
    "mopub.com",
    "kochava.com",
    "branch.io",
    "sentry.io",
    "bugsnag.com",
    "hockeyapp.net",
    "fabric.io",
    "scorecardresearch.com",
    "quantserve.com",
    "inmobi.com",
    "fyber.com",
    "sponsorpay.com",
    "adcolony.com",
    "heyzap.com",
    "kiip.me",
    "upsight-api.com",
    "kontagent.net",
    "localytics.com",
    "getjar.com",
    "aarki.net",
    "aarki.com",
    "mixpanel.com",
    "amplitude.com",
    "segment.io",
    "segment.com",
];

/// Billing, real-money store, and offer-wall host suffixes never captured into the vault.
const BILLING_AND_STORE_SUFFIXES: &[&str] = &[
    "play.googleapis.com",
    "android.clients.google.com",
    "payments.google.com",
    "buy.itunes.apple.com",
    "sandbox.itunes.apple.com",
    "store.apple.com",
    "in-app-purchasing.amazon.com",
    "mas-sdk.amazon.com",
    "offertoro.com",
    "aarki.net",
    "getjar.com",
];

/// Path fragments indicating real-money purchases, payment verification, or OAuth secret submission.
const SENSITIVE_PATH_FRAGMENTS: &[&str] = &[
    "/oauth/",
    "/oauth2/",
    "/auth/token",
    "/token/refresh",
    "/billing/",
    "/purchase/verify",
    "/iap/verify",
    "/verifyreceipt",
    "/verify_receipt",
    "/storekit/",
    "/payments/",
    "/checkout/",
];

/// Storm8/TeamLava real-money store and offer-wall methods never captured.
const BLOCKED_QUERY_METHODS: &[&str] = &[
    "getoffers",
    "getaarkioffers",
    "confirmgetjar",
    "processandroidmarkettransactions",
    "processamazonmarkettransaction",
    "verifyreceipt",
    "verifypurchase",
];

/// Form/JSON field names indicating a user password or payment card secret.
const SECRET_FIELD_MARKERS: &[&str] = &[
    "password=",
    "\"password\"",
    "passwd=",
    "\"passwd\"",
    "credit_card",
    "card_number",
    "\"cvv\"",
    "cvv=",
    "\"access_token\"",
    "\"refresh_token\"",
    "\"client_secret\"",
];

/// Returns true when `host` belongs to a known ad network, tracker, or crash-reporting service.
pub fn is_ad_or_tracker_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    host_matches_any(&lower, AD_AND_TRACKER_SUFFIXES)
}

/// Returns true when `host` belongs to a known real-money store or billing backend.
pub fn is_billing_host(host: &str) -> bool {
    let lower = host.trim().to_ascii_lowercase();
    host_matches_any(&lower, BILLING_AND_STORE_SUFFIXES)
}

/// Returns a short plain-English reason when `request` must not be captured into the vault.
pub fn skip_capture_reason(request: &Request) -> Option<&'static str> {
    if is_ad_or_tracker_host(&request.host) {
        return Some("ad or analytics host");
    }
    if is_billing_host(&request.host) {
        return Some("real-money store or billing host");
    }
    let path_lower = request.normalized_path().to_ascii_lowercase();
    if SENSITIVE_PATH_FRAGMENTS
        .iter()
        .any(|fragment| path_lower.contains(fragment))
    {
        return Some("authentication or payment endpoint");
    }
    if let Some(method) = request.query().get("method") {
        let method_lower = method.to_ascii_lowercase();
        if BLOCKED_QUERY_METHODS.contains(&method_lower.as_str()) {
            return Some("store or offer-wall API method");
        }
    }
    if !request.body.is_empty() && request.body.len() <= 65_536 {
        let body_lower = String::from_utf8_lossy(&request.body).to_ascii_lowercase();
        if SECRET_FIELD_MARKERS.iter().any(|marker| body_lower.contains(marker)) {
            return Some("request body carries password or payment credentials");
        }
    }
    None
}

fn host_matches_any(host: &str, suffixes: &[&str]) -> bool {
    suffixes.iter().any(|suffix| {
        host == *suffix
            || (host.len() > suffix.len()
                && host.ends_with(suffix)
                && host.as_bytes()[host.len() - suffix.len() - 1] == b'.')
    })
}
