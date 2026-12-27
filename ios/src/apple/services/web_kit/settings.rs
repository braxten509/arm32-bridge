//! The newer switches of web views and their settings, and media and capture state.
//!
//! Used by `super` for registration. Uses `crate::apple::shared::described` for plain settings.
//!
//! Main parts, in order: the table, `register`, and the viewport insets.
//!
//! With the page shown as text, no media plays and no camera or microphone is ever in use.

use crate::apple::screens::controls::Insets;
use crate::apple::shared::described::Answer::{Nothing, Tell, Whole};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole as Number};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "WKWebViewConfiguration",
        properties: &[
            ("webExtensionController", Strong),
            ("ignoresViewportScaleLimits", Flag(false)),
            ("allowsInlinePredictions", Flag(false)),
            ("supportsAdaptiveImageGlyph", Flag(false)),
            ("showsSystemScreenTimeBlockingView", Flag(true)),
            ("selectionGranularity", Number(0)),
            ("writingToolsBehavior", Number(0)),
            ("mediaPlaybackAllowsAirPlay", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "WKWebpagePreferences",
        properties: &[
            ("lockdownModeEnabled", Flag(false)),
            ("preferredHTTPSNavigationPolicy", Number(0)),
            ("securityRestrictionMode", Number(0)),
        ],
        ..BARE
    },
    Described {
        name: "WKPreferences",
        properties: &[
            ("shouldPrintBackgrounds", Flag(false)),
            ("tabFocusesLinks", Flag(false)),
            ("siteSpecificQuirksModeEnabled", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "WKWebView",
        properties: &[
            ("mediaType", Copied),
            ("findInteractionEnabled", Flag(false)),
            ("findDelegate", Weak),
        ],
        of_object: &[
            // No certificates come with what the network layer fetches, so there is none to hand out.
            ("serverTrust", Nothing),
            ("cameraCaptureState", Whole(0)),
            ("microphoneCaptureState", Whole(0)),
            ("fullscreenState", Whole(0)),
            ("isBlockedByScreenTime", Whole(0)),
            ("isWritingToolsActive", Whole(0)),
            ("findInteraction", Nothing),
            ("setCameraCaptureState:completionHandler:", Tell(1, &[])),
            ("setMicrophoneCaptureState:completionHandler:", Tell(1, &[])),
            ("pauseAllMediaPlaybackWithCompletionHandler:", Tell(0, &[])),
            ("closeAllMediaPresentationsWithCompletionHandler:", Tell(0, &[])),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    extend(CLASSES);
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("minimumViewportInset", minimum_inset as usize),
            ("maximumViewportInset", maximum_inset as usize),
            ("setMinimumViewportInset:maximumViewportInset:", set_insets as usize),
        ],
    );
}

fn read_inset(view: Id, keys: [&'static str; 4]) -> Insets {
    let [top, left, bottom, right] = keys.map(|key| property_get(view, key).map_or(0.0, f64::from_bits));
    Insets {
        top,
        left,
        bottom,
        right,
    }
}

fn keep_inset(view: Id, keys: [&'static str; 4], inset: Insets) {
    for (key, value) in keys.into_iter().zip([inset.top, inset.left, inset.bottom, inset.right]) {
        property_set(view, key, value.to_bits());
    }
}

const LOWEST: [&str; 4] = ["minimumTop", "minimumLeft", "minimumBottom", "minimumRight"];
const HIGHEST: [&str; 4] = ["maximumTop", "maximumLeft", "maximumBottom", "maximumRight"];

extern "C" fn minimum_inset(this: Id, _: Sel) -> Insets {
    read_inset(this, LOWEST)
}

extern "C" fn maximum_inset(this: Id, _: Sel) -> Insets {
    read_inset(this, HIGHEST)
}

extern "C" fn set_insets(this: Id, _: Sel, minimum: Insets, maximum: Insets) {
    keep_inset(this, LOWEST, minimum);
    keep_inset(this, HIGHEST, maximum);
}
