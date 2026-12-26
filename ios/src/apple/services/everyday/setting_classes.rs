//! Apple classes that only keep settings, as tables: notification buttons, shortcuts, remote commands and more.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Games fill these in and hand them on; nothing here has to act. The media remote's commands take
//! handlers that never run, as this phone's own controls are not wired to games.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{
    Fill, Itself, Make, NoPlace, Nothing, Part, Sent, Shared, Tell, TellElsewhere, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::{describe, Described, Kind, Told, BARE};

const NO: isize = 0;
const YES: isize = 1;
const NIL: Told = Told::Whole(0);

pub(super) fn register() {
    for table in [NOTIFICATIONS, SHORTCUTS, REMOTE, DOWNLOADS, TEXTS] {
        describe(table);
    }
}

const NOTIFICATIONS: &[Described] = &[
    Described {
        name: "UNNotificationActionIcon",
        properties: &[("imageName", Copied)],
        of_class: &[
            ("iconWithTemplateImageName:", Make(&["imageName"])),
            ("iconWithSystemImageName:", Make(&["imageName"])),
        ],
        ..BARE
    },
    Described {
        name: "UNNotificationAction",
        properties: &[
            ("identifier", Copied),
            ("title", Copied),
            ("options", Kind::Whole(0)),
            ("icon", Copied),
        ],
        of_class: &[
            (
                "actionWithIdentifier:title:options:",
                Make(&["identifier", "title", "options"]),
            ),
            (
                "actionWithIdentifier:title:options:icon:",
                Make(&["identifier", "title", "options", "icon"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UNTextInputNotificationAction",
        parent: "UNNotificationAction",
        properties: &[("textInputButtonTitle", Copied), ("textInputPlaceholder", Copied)],
        of_class: &[
            (
                "actionWithIdentifier:title:options:textInputButtonTitle:textInputPlaceholder:",
                Make(&[
                    "identifier",
                    "title",
                    "options",
                    "textInputButtonTitle",
                    "textInputPlaceholder",
                ]),
            ),
            (
                "actionWithIdentifier:title:options:icon:textInputButtonTitle:textInputPlaceholder:",
                Make(&[
                    "identifier",
                    "title",
                    "options",
                    "icon",
                    "textInputButtonTitle",
                    "textInputPlaceholder",
                ]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UNNotificationCategory",
        properties: &[
            ("identifier", Copied),
            ("actions", Copied),
            ("intentIdentifiers", Copied),
            ("options", Kind::Whole(0)),
            ("hiddenPreviewsBodyPlaceholder", Kind::Text("")),
            ("categorySummaryFormat", Kind::Text("")),
        ],
        of_class: &[
            (
                "categoryWithIdentifier:actions:intentIdentifiers:options:",
                Make(&["identifier", "actions", "intentIdentifiers", "options"]),
            ),
            (
                "categoryWithIdentifier:actions:intentIdentifiers:hiddenPreviewsBodyPlaceholder:options:",
                Make(&[
                    "identifier",
                    "actions",
                    "intentIdentifiers",
                    "hiddenPreviewsBodyPlaceholder",
                    "options",
                ]),
            ),
            (
                concat!(
                    "categoryWithIdentifier:actions:intentIdentifiers:hiddenPreviewsBodyPlaceholder:",
                    "categorySummaryFormat:options:"
                ),
                Make(&[
                    "identifier",
                    "actions",
                    "intentIdentifiers",
                    "hiddenPreviewsBodyPlaceholder",
                    "categorySummaryFormat",
                    "options",
                ]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UNNotification",
        properties: &[("date", Copied), ("request", Copied)],
        ..BARE
    },
    Described {
        name: "UNNotificationResponse",
        properties: &[("notification", Copied), ("actionIdentifier", Copied)],
        ..BARE
    },
    Described {
        name: "UNTextInputNotificationResponse",
        parent: "UNNotificationResponse",
        properties: &[("userText", Copied)],
        ..BARE
    },
    Described {
        name: "UNNotificationServiceExtension",
        of_object: &[
            ("didReceiveNotificationRequest:withContentHandler:", Nothing),
            ("serviceExtensionTimeWillExpire", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "UIUserNotificationAction",
        properties: &[
            ("identifier", Copied),
            ("title", Copied),
            ("behavior", Kind::Whole(0)),
            ("parameters", Copied),
            ("activationMode", Kind::Whole(0)),
            ("authenticationRequired", Flag(false)),
            ("destructive", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "UIMutableUserNotificationAction",
        parent: "UIUserNotificationAction",
        ..BARE
    },
    Described {
        name: "UIUserNotificationCategory",
        properties: &[("identifier", Copied), ("actions", Copied)],
        of_object: &[("actionsForContext:", Nothing)],
        ..BARE
    },
    Described {
        name: "UIMutableUserNotificationCategory",
        parent: "UIUserNotificationCategory",
        of_object: &[("setActions:forContext:", Fill(&["actions"]))],
        ..BARE
    },
];

const SHORTCUTS: &[Described] = &[
    Described {
        name: "UIApplicationShortcutIcon",
        properties: &[("imageName", Copied), ("type", Kind::Whole(0))],
        of_class: &[
            ("iconWithType:", Make(&["type"])),
            ("iconWithTemplateImageName:", Make(&["imageName"])),
            ("iconWithSystemImageName:", Make(&["imageName"])),
        ],
        ..BARE
    },
    Described {
        name: "UIApplicationShortcutItem",
        properties: &[
            ("type", Copied),
            ("localizedTitle", Copied),
            ("localizedSubtitle", Copied),
            ("icon", Copied),
            ("userInfo", Copied),
            ("targetContentIdentifier", Copied),
        ],
        of_object: &[
            ("initWithType:localizedTitle:", Fill(&["type", "localizedTitle"])),
            (
                "initWithType:localizedTitle:localizedSubtitle:icon:userInfo:",
                Fill(&["type", "localizedTitle", "localizedSubtitle", "icon", "userInfo"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UIMutableApplicationShortcutItem",
        parent: "UIApplicationShortcutItem",
        ..BARE
    },
    Described {
        name: "UIMenuElement",
        properties: &[
            ("title", Kind::Text("")),
            ("subtitle", Copied),
            ("image", Strong),
            ("identifier", Copied),
        ],
        ..BARE
    },
    Described {
        name: "UIMenu",
        parent: "UIMenuElement",
        properties: &[
            ("options", Kind::Whole(0)),
            ("children", Copied),
            ("preferredElementSize", Kind::Whole(2)),
        ],
        of_class: &[
            ("menuWithTitle:children:", Make(&["title", "children"])),
            ("menuWithChildren:", Make(&["children"])),
            (
                "menuWithTitle:image:identifier:options:children:",
                Make(&["title", "image", "identifier", "options", "children"]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "UIImageConfiguration",
        of_object: &[("configurationByApplyingConfiguration:", Itself)],
        properties: &[("traitCollection", Strong)],
        ..BARE
    },
    Described {
        name: "UIImageSymbolConfiguration",
        parent: "UIImageConfiguration",
        properties: &[
            ("pointSize", Kind::Real(0.0)),
            ("weight", Kind::Whole(0)),
            ("scale", Kind::Whole(-1)),
            ("textStyle", Copied),
        ],
        of_class: &[
            ("unspecifiedConfiguration", Shared),
            ("configurationWithScale:", Make(&["scale"])),
            ("configurationWithPointSize:", Make(&["pointSize"])),
            ("configurationWithWeight:", Make(&["weight"])),
            ("configurationWithPointSize:weight:", Make(&["pointSize", "weight"])),
            (
                "configurationWithPointSize:weight:scale:",
                Make(&["pointSize", "weight", "scale"]),
            ),
            ("configurationWithTextStyle:", Make(&["textStyle"])),
            ("configurationWithTextStyle:scale:", Make(&["textStyle", "scale"])),
        ],
        ..BARE
    },
];

const REMOTE: &[Described] = &[
    Described {
        name: "MPNowPlayingInfoCenter",
        properties: &[("nowPlayingInfo", Copied), ("playbackState", Kind::Whole(0))],
        of_class: &[("defaultCenter", Shared)],
        ..BARE
    },
    Described {
        name: "MPRemoteCommand",
        properties: &[("enabled", Flag(true))],
        of_object: &[
            ("addTarget:action:", Nothing),
            ("addTargetWithHandler:", Itself),
            ("removeTarget:", Nothing),
            ("removeTarget:action:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MPSkipIntervalCommand",
        parent: "MPRemoteCommand",
        properties: &[("preferredIntervals", Copied)],
        ..BARE
    },
    Described {
        name: "MPFeedbackCommand",
        parent: "MPRemoteCommand",
        properties: &[
            ("active", Flag(false)),
            ("localizedTitle", Copied),
            ("localizedShortTitle", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MPRatingCommand",
        parent: "MPRemoteCommand",
        properties: &[
            ("minimumRating", Kind::Single(0.0)),
            ("maximumRating", Kind::Single(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "MPChangePlaybackRateCommand",
        parent: "MPRemoteCommand",
        properties: &[("supportedPlaybackRates", Copied)],
        ..BARE
    },
    Described {
        name: "MPChangePlaybackPositionCommand",
        parent: "MPRemoteCommand",
        ..BARE
    },
    Described {
        name: "MPChangeRepeatModeCommand",
        parent: "MPRemoteCommand",
        properties: &[("currentRepeatType", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MPChangeShuffleModeCommand",
        parent: "MPRemoteCommand",
        properties: &[("currentShuffleType", Kind::Whole(0))],
        ..BARE
    },
    Described {
        name: "MPRemoteCommandCenter",
        of_class: &[("sharedCommandCenter", Shared)],
        of_object: &[
            ("pauseCommand", Part("MPRemoteCommand")),
            ("playCommand", Part("MPRemoteCommand")),
            ("stopCommand", Part("MPRemoteCommand")),
            ("togglePlayPauseCommand", Part("MPRemoteCommand")),
            ("enableLanguageOptionCommand", Part("MPRemoteCommand")),
            ("disableLanguageOptionCommand", Part("MPRemoteCommand")),
            ("nextTrackCommand", Part("MPRemoteCommand")),
            ("previousTrackCommand", Part("MPRemoteCommand")),
            ("seekForwardCommand", Part("MPRemoteCommand")),
            ("seekBackwardCommand", Part("MPRemoteCommand")),
            ("skipForwardCommand", Part("MPSkipIntervalCommand")),
            ("skipBackwardCommand", Part("MPSkipIntervalCommand")),
            ("changePlaybackRateCommand", Part("MPChangePlaybackRateCommand")),
            ("changePlaybackPositionCommand", Part("MPChangePlaybackPositionCommand")),
            ("changeRepeatModeCommand", Part("MPChangeRepeatModeCommand")),
            ("changeShuffleModeCommand", Part("MPChangeShuffleModeCommand")),
            ("ratingCommand", Part("MPRatingCommand")),
            ("likeCommand", Part("MPFeedbackCommand")),
            ("dislikeCommand", Part("MPFeedbackCommand")),
            ("bookmarkCommand", Part("MPFeedbackCommand")),
        ],
        ..BARE
    },
];

/// Files Apple would fetch only when asked for lie inside the game here, so they are always there.
const DOWNLOADS: &[Described] = &[
    Described {
        name: "NSBundleResourceRequest",
        properties: &[("tags", Copied), ("loadingPriority", Kind::Real(0.5))],
        of_object: &[
            ("initWithTags:", Fill(&["tags"])),
            ("initWithTags:bundle:", Fill(&["tags"])),
            ("bundle", Sent("NSBundle", "mainBundle")),
            (
                "beginAccessingResourcesWithCompletionHandler:",
                TellElsewhere(0, &[NIL]),
            ),
            (
                "conditionallyBeginAccessingResourcesWithCompletionHandler:",
                TellElsewhere(0, &[Told::Whole(YES)]),
            ),
            ("endAccessingResources", Nothing),
            ("progress", Part("NSProgress")),
        ],
        ..BARE
    },
    Described {
        name: "GKAccessPoint",
        properties: &[
            ("active", Flag(false)),
            ("showHighlights", Flag(false)),
            ("location", Kind::Whole(0)),
            ("parentWindow", Weak),
        ],
        of_class: &[("shared", Shared)],
        of_object: &[
            ("isVisible", Whole(NO)),
            ("isPresentingGameCenter", Whole(NO)),
            ("frameInScreenCoordinates", NoPlace),
            ("triggerAccessPointWithHandler:", Tell(0, &[])),
            ("triggerAccessPointWithState:handler:", Tell(1, &[])),
        ],
        ..BARE
    },
    Described {
        name: "GKSavedGame",
        properties: &[("name", Copied), ("deviceName", Copied), ("modificationDate", Copied)],
        ..BARE
    },
];

const TEXTS: &[Described] = &[Described {
    name: "NSStringDrawingContext",
    properties: &[
        ("minimumScaleFactor", Kind::Real(0.0)),
        ("actualScaleFactor", Kind::Real(1.0)),
        ("minimumTrackingAdjustment", Kind::Real(0.0)),
        ("actualTrackingAdjustment", Kind::Real(0.0)),
    ],
    ..BARE
}];
