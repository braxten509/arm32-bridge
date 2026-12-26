//! Calls a game waits for an answer to and that this phone can't do: each one answers soon that it can't.
//!
//! Without them a game that asks would wait forever. Statuses say what an iPhone says where the player
//! refused or isn't signed in.
//!
//! Used by `super::register`, which leaves what a class already answers as it is. Uses
//! `crate::apple::shared::described`.
//!
//! Main parts, in order: the answers, `register`, and the tables by framework.

use crate::apple::shared::described::Answer::{Tell, TellElsewhere, Whole};
use crate::apple::shared::described::Told::{self, EmptyList, Failure, Whole as Says};
use crate::apple::shared::described::{extend, Described, BARE};

const NIL: Told = Says(0);
const NO: Told = Says(0);
/// `CLAuthorizationStatusDenied` and `MPMediaLibraryAuthorizationStatusDenied`.
const PLACE_DENIED: isize = 2;
const MUSIC_DENIED: isize = 1;
const CLOUD: Told = Failure("CKErrorDomain", 9, "This request requires an authenticated account");
const SHOP: Told = Failure(
    "SKErrorDomain",
    6,
    "The user has not allowed access to Cloud service information",
);
const NO_PLACES: Told = Failure("kCLErrorDomain", 2, "The network is unavailable");
const NO_GAME_CENTER: Told = Failure(
    "GKErrorDomain",
    6,
    "The requested operation could not be completed because local player has not been authenticated.",
);
const NO_SOUND_UNIT: Told = Failure("NSOSStatusErrorDomain", -3000, "There is no such sound unit");
const NO_ACCOUNT: Told = Failure("com.apple.accounts", 6, "There is no account of this kind");
const NO_CLIP: Told = Failure(
    "com.apple.ReplayKit.RPRecordingErrorDomain",
    -5803,
    "Recording is not available",
);
const NO_MUSIC: Told = Failure("MPErrorDomain", 1, "The music library may not be used");

pub(super) fn register() {
    for table in [CLOUD_CALLS, GAME_CALLS, MEDIA_CALLS, OTHER_CALLS] {
        extend(table);
    }
}

const CLOUD_CALLS: &[Described] = &[
    Described {
        name: "CKDatabase",
        of_object: &[
            (
                "fetchAllRecordZonesWithCompletionHandler:",
                TellElsewhere(0, &[NIL, CLOUD]),
            ),
            (
                "fetchRecordZoneWithID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            ("saveRecordZone:completionHandler:", TellElsewhere(1, &[NIL, CLOUD])),
            (
                "deleteRecordZoneWithID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "fetchSubscriptionWithID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "deleteSubscriptionWithID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "CKContainer",
        of_object: &[
            (
                "statusForApplicationPermission:completionHandler:",
                TellElsewhere(1, &[Says(0), CLOUD]),
            ),
            (
                "discoverAllIdentitiesWithCompletionHandler:",
                TellElsewhere(0, &[NIL, CLOUD]),
            ),
            (
                "discoverUserIdentityWithUserRecordID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "discoverUserIdentityWithEmailAddress:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "discoverUserIdentityWithPhoneNumber:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "fetchAllLongLivedOperationIDsWithCompletionHandler:",
                TellElsewhere(0, &[EmptyList, NIL]),
            ),
            (
                "fetchLongLivedOperationWithID:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "acceptShareMetadata:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
            (
                "fetchShareMetadataWithURL:completionHandler:",
                TellElsewhere(1, &[NIL, CLOUD]),
            ),
        ],
        ..BARE
    },
];

const GAME_CALLS: &[Described] = &[
    Described {
        name: "GKAccessPoint",
        of_object: &[
            ("triggerAccessPointWithAchievementID:handler:", Tell(1, &[])),
            ("triggerAccessPointWithLeaderboardSetID:handler:", Tell(1, &[])),
            (
                "triggerAccessPointWithLeaderboardID:playerScope:timeScope:handler:",
                Tell(3, &[]),
            ),
            ("triggerAccessPointWithPlayer:handler:", Tell(1, &[])),
            ("triggerAccessPointForChallengesWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForFriendingWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForPlayTogetherWithHandler:", Tell(0, &[])),
            ("triggerAccessPointForArcadeWithHandler:", Tell(0, &[])),
        ],
        ..BARE
    },
    Described {
        name: "GKMatchmaker",
        of_object: &[
            (
                "findMatchedPlayers:withCompletionHandler:",
                Tell(1, &[NIL, NO_GAME_CENTER]),
            ),
            (
                "queryQueueActivity:withCompletionHandler:",
                Tell(1, &[Says(0), NO_GAME_CENTER]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "GKMatch",
        of_object: &[
            ("rematchWithCompletionHandler:", Tell(0, &[NIL, NO_GAME_CENTER])),
            ("chooseBestHostPlayerWithCompletionHandler:", Tell(0, &[NIL])),
        ],
        ..BARE
    },
    Described {
        name: "GKTurnBasedMatch",
        of_object: &[
            ("rematchWithCompletionHandler:", Tell(0, &[NIL, NO_GAME_CENTER])),
            ("acceptInviteWithCompletionHandler:", Tell(0, &[NIL, NO_GAME_CENTER])),
            ("declineInviteWithCompletionHandler:", Tell(0, &[NO_GAME_CENTER])),
        ],
        ..BARE
    },
    Described {
        name: "GKSavedGame",
        of_object: &[("loadDataWithCompletionHandler:", Tell(0, &[NIL, NO_GAME_CENTER]))],
        ..BARE
    },
];

const MEDIA_CALLS: &[Described] = &[
    Described {
        name: "MPMediaLibrary",
        of_class: &[
            ("authorizationStatus", Whole(MUSIC_DENIED)),
            ("requestAuthorization:", TellElsewhere(0, &[Says(MUSIC_DENIED)])),
        ],
        of_object: &[
            (
                "addItemWithProductID:completionHandler:",
                TellElsewhere(1, &[EmptyList, NO_MUSIC]),
            ),
            (
                "getPlaylistWithUUID:creationMetadata:completionHandler:",
                TellElsewhere(2, &[NIL, NO_MUSIC]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "MPMusicPlayerController",
        of_object: &[("prepareToPlayWithCompletionHandler:", Tell(0, &[NO_MUSIC]))],
        ..BARE
    },
    Described {
        name: "SKCloudServiceController",
        of_object: &[
            (
                "requestStorefrontCountryCodeWithCompletionHandler:",
                TellElsewhere(0, &[NIL, SHOP]),
            ),
            (
                "requestStorefrontIdentifierWithCompletionHandler:",
                TellElsewhere(0, &[NIL, SHOP]),
            ),
            (
                "requestUserTokenForDeveloperToken:completionHandler:",
                TellElsewhere(1, &[NIL, SHOP]),
            ),
            (
                "requestPersonalizationTokenForClientToken:withCompletionHandler:",
                TellElsewhere(1, &[NIL, SHOP]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "AVAudioUnit",
        of_class: &[(
            "instantiateWithComponentDescription:options:completionHandler:",
            TellElsewhere(2, &[NIL, NO_SOUND_UNIT]),
        )],
        ..BARE
    },
    Described {
        name: "AVSpeechSynthesizer",
        of_class: &[
            ("personalVoiceAuthorizationStatus", Whole(2)),
            (
                "requestPersonalVoiceAuthorizationWithCompletionHandler:",
                TellElsewhere(0, &[Says(2)]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "RPScreenRecorder",
        // The clip's length is not among the whole-number arguments.
        of_object: &[(
            "exportClipToURL:duration:completionHandler:",
            TellElsewhere(1, &[NO_CLIP]),
        )],
        ..BARE
    },
];

const OTHER_CALLS: &[Described] = &[
    Described {
        name: "CLLocationManager",
        of_object: &[
            ("authorizationStatus", Whole(PLACE_DENIED)),
            ("accuracyAuthorization", Whole(0)),
            (
                "requestTemporaryFullAccuracyAuthorizationWithPurposeKey:completion:",
                Tell(1, &[NO_PLACES]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "CLGeocoder",
        of_object: &[
            (
                "geocodeAddressDictionary:completionHandler:",
                Tell(1, &[NIL, NO_PLACES]),
            ),
            (
                "geocodeAddressString:inRegion:completionHandler:",
                Tell(2, &[NIL, NO_PLACES]),
            ),
            (
                "geocodeAddressString:inRegion:preferredLocale:completionHandler:",
                Tell(3, &[NIL, NO_PLACES]),
            ),
            ("geocodePostalAddress:completionHandler:", Tell(1, &[NIL, NO_PLACES])),
        ],
        ..BARE
    },
    Described {
        name: "CMMotionManager",
        of_class: &[("authorizationStatus", Whole(3))],
        ..BARE
    },
    Described {
        name: "ACAccountStore",
        of_object: &[
            (
                "saveAccount:withCompletionHandler:",
                TellElsewhere(1, &[NO, NO_ACCOUNT]),
            ),
            (
                "removeAccount:withCompletionHandler:",
                TellElsewhere(1, &[NO, NO_ACCOUNT]),
            ),
            // `ACAccountCredentialRenewResultFailed`.
            (
                "renewCredentialsForAccount:completion:",
                TellElsewhere(1, &[Says(2), NO_ACCOUNT]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "WKHTTPCookieStore",
        of_object: &[
            ("setCookies:completionHandler:", Tell(1, &[])),
            ("getCookiesForURL:completionHandler:", Tell(1, &[EmptyList])),
        ],
        ..BARE
    },
    Described {
        name: "WKWebView",
        of_object: &[
            ("setAllMediaPlaybackSuspended:completionHandler:", Tell(1, &[])),
            ("requestMediaPlaybackStateWithCompletionHandler:", Tell(0, &[Says(0)])),
        ],
        ..BARE
    },
    Described {
        name: "NSUserActivity",
        of_class: &[
            (
                "deleteAllSavedUserActivitiesWithCompletionHandler:",
                TellElsewhere(0, &[]),
            ),
            (
                "deleteSavedUserActivitiesWithPersistentIdentifiers:completionHandler:",
                TellElsewhere(1, &[]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "NSURLCredentialStorage",
        of_object: &[
            (
                "getCredentialsForProtectionSpace:task:completionHandler:",
                TellElsewhere(2, &[NIL]),
            ),
            (
                "getDefaultCredentialForProtectionSpace:task:completionHandler:",
                TellElsewhere(2, &[NIL]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "CSSearchableIndex",
        of_object: &[
            (
                "endIndexBatchWithClientState:completionHandler:",
                TellElsewhere(1, &[NIL]),
            ),
            (
                "fetchLastClientStateWithCompletionHandler:",
                TellElsewhere(0, &[NIL, NIL]),
            ),
        ],
        ..BARE
    },
];
