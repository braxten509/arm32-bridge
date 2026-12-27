//! `WKWebView`'s and its configuration's smaller settings.
//!
//! Loading, scripts and history are in `services::web_kit`.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{object, stored_settings}` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`.

use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime;

/// Adds the methods to `WKWebView`, `WKWebViewConfiguration` and `WKPreferences`.
pub(super) fn register() {
    let web = runtime::class_named("WKWebView");
    stored_settings(
        web,
        &[
            ("UIDelegate", Setting::Weak),
            ("title", Setting::Copied),
            ("allowsLinkPreview", Setting::Flag(true)),
            ("allowsBackForwardNavigationGestures", Setting::Flag(false)),
            ("isInspectable", Setting::Flag(false)),
            ("inspectable", Setting::Flag(false)),
        ],
    );
    let configuration = runtime::class_named("WKWebViewConfiguration");
    stored_settings(
        configuration,
        &[
            ("requiresUserActionForMediaPlayback", Setting::Flag(true)),
            ("limitsNavigationsToAppBoundDomains", Setting::Flag(false)),
            ("upgradeKnownHostsToHTTPS", Setting::Flag(true)),
        ],
    );
    let preferences = runtime::class_named("WKPreferences");
    if preferences != 0 {
        stored_settings(preferences, &[("inactiveSchedulingPolicy", Setting::Integer(0))]);
    }
}
