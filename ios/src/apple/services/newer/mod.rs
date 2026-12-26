//! What later systems than iOS 6 added to the service classes: sound, Game Center, the shop, the clipboard, web views.
//!
//! Used by `apple::register`, near the end, so that anything a class already answers stays as it is.
//! Uses its own parts and `shared::described`.
//!
//! Main parts, in order: the parts, the tables of plain answers, and `register`.

mod absent_calls;
mod absent_media;
mod absent_people;
mod clipboard;
mod cloud_operations;
mod games;
mod lists;
mod rarer;
mod small_settings;
mod sound;
mod waited_for;

use crate::apple::shared::described::Answer::{EmptyList, Nothing, Part, Tell, Whole as Number};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Text, Weak, Whole};
use crate::apple::shared::described::Told::{EmptyList as NoList, Failure, Whole as Says};
use crate::apple::shared::described::{describe, extend, Described, BARE};

/// `WKErrorUnknown`.
const NO_PAGE: isize = 1;

const NEW_CLASSES: &[Described] = &[
    // The pages gone through: none, as no page is ever shown.
    Described {
        name: "WKBackForwardList",
        of_object: &[
            ("currentItem", Number(0)),
            ("backItem", Number(0)),
            ("forwardItem", Number(0)),
            ("backList", EmptyList),
            ("forwardList", EmptyList),
        ],
        ..BARE
    },
];

const ADDED: &[Described] = &[
    Described {
        name: "WKWebView",
        properties: &[
            ("pageZoom", Real(1.0)),
            ("themeColor", Strong),
            ("underPageBackgroundColor", Strong),
        ],
        of_object: &[
            ("backForwardList", Part("WKBackForwardList")),
            ("goToBackForwardListItem:", Number(0)),
            ("serverTrust", Number(0)),
            (
                "createPDFWithConfiguration:completionHandler:",
                Tell(
                    1,
                    &[
                        Says(0),
                        Failure("WKErrorDomain", NO_PAGE, "The page couldn't be loaded."),
                    ],
                ),
            ),
            ("closeAllMediaPresentationsWithCompletionHandler:", Tell(0, &[])),
            ("pauseAllMediaPlaybackWithCompletionHandler:", Tell(0, &[])),
        ],
        ..BARE
    },
    Described {
        name: "SKPaymentQueue",
        properties: &[("delegate", Weak)],
        of_object: &[
            // Which country's shop it is can't be known without Apple's servers.
            ("storefront", Number(0)),
            ("showPriceConsentIfNeeded", Nothing),
            ("presentCodeRedemptionSheet", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVAudioEngine",
        properties: &[("musicSequence", Weak)],
        ..BARE
    },
    Described {
        name: "AVSpeechSynthesizer",
        properties: &[("outputChannels", Copied)],
        // Speech goes to the phone's own voice, so there is no sound to hand out.
        of_object: &[("writeUtterance:toBufferCallback:", Nothing)],
        ..BARE
    },
    Described {
        name: "GCController",
        of_object: &[("input", Number(0))],
        ..BARE
    },
    Described {
        name: "CAMetalLayer",
        properties: &[
            ("wantsExtendedDynamicRangeContent", Flag(false)),
            ("developerHUDProperties", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CALayer",
        properties: &[("contentsFormat", Text("RGBA8"))],
        ..BARE
    },
    Described {
        name: "NSPredicate",
        of_object: &[("allowEvaluation", Nothing)],
        ..BARE
    },
    Described {
        name: "NSSortDescriptor",
        of_object: &[("allowEvaluation", Nothing)],
        ..BARE
    },
    Described {
        name: "UIPasteboard",
        of_object: &[
            ("itemProviders", EmptyList),
            // Nothing is looked for in what the player copied.
            (
                "detectPatternsForPatterns:completionHandler:",
                Tell(1, &[NoList, Says(0)]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AVAudioSession",
        properties: &[
            ("routeSharingPolicy", Whole(0)),
            ("allowHapticsAndSystemSoundsDuringRecording", Flag(false)),
        ],
        ..BARE
    },
];

pub fn register() {
    describe(NEW_CLASSES);
    extend(ADDED);
    sound::register();
    games::register();
    clipboard::register();
    lists::register();
    rarer::register();
    absent_calls::register();
    absent_media::register();
    absent_people::register();
    cloud_operations::register();
    waited_for::register();
    small_settings::register();
}
