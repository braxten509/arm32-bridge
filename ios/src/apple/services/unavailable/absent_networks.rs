//! Apple services this phone lacks, as tables: nearby players, iCloud, search, wallet, and places.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Each answers as an iPhone does where the player said no or the part is missing: "denied", "not
//! available", an empty list, or an error handed to the block. Error and status numbers are Apple's
//! documented ones.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fill, Itself, Make, Nothing, Set, Shared, SharedOf, Tell, TellElsewhere, Text, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Weak};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};

const NO: isize = 0;
const YES: isize = 1;
const NIL: Told = Told::Whole(0);
/// What most of these frameworks count as "the player said no".
const DENIED: isize = 2;
const NOT_SIGNED_IN: Told = Failure("CKErrorDomain", 9, "This request requires an authenticated account");
const NO_PLACES: Told = Failure("kCLErrorDomain", 2, "The network is unavailable");

pub(super) fn register() {
    for table in [NEARBY, CLOUD, SEARCH, OLD_NEARBY, WALLET, PLACES] {
        describe(table);
    }
}

/// Players nearby: nobody is ever found.
const NEARBY: &[Described] = &[
    Described {
        name: "MCPeerID",
        properties: &[("displayName", Copied)],
        of_object: &[("initWithDisplayName:", Fill(&["displayName"]))],
        ..BARE
    },
    Described {
        name: "MCSession",
        properties: &[
            ("delegate", Weak),
            ("myPeerID", Strong),
            ("securityIdentity", Copied),
            ("encryptionPreference", Kind::Whole(1)),
        ],
        of_object: &[
            ("initWithPeer:", Fill(&["myPeerID"])),
            (
                "initWithPeer:securityIdentity:encryptionPreference:",
                Fill(&["myPeerID", "securityIdentity", "encryptionPreference"]),
            ),
            ("connectedPeers", EmptyList),
            ("sendData:toPeers:withMode:error:", Whole(NO)),
            ("disconnect", Nothing),
            ("cancelConnectPeer:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MCNearbyServiceAdvertiser",
        properties: &[
            ("delegate", Weak),
            ("myPeerID", Strong),
            ("discoveryInfo", Copied),
            ("serviceType", Copied),
        ],
        of_object: &[
            (
                "initWithPeer:discoveryInfo:serviceType:",
                Fill(&["myPeerID", "discoveryInfo", "serviceType"]),
            ),
            ("startAdvertisingPeer", Nothing),
            ("stopAdvertisingPeer", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MCNearbyServiceBrowser",
        properties: &[("delegate", Weak), ("myPeerID", Strong), ("serviceType", Copied)],
        of_object: &[
            ("initWithPeer:serviceType:", Fill(&["myPeerID", "serviceType"])),
            ("startBrowsingForPeers", Nothing),
            ("stopBrowsingForPeers", Nothing),
            ("invitePeer:toSession:withContext:timeout:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MCAdvertiserAssistant",
        properties: &[
            ("delegate", Weak),
            ("serviceType", Copied),
            ("discoveryInfo", Copied),
            ("session", Strong),
        ],
        of_object: &[
            (
                "initWithServiceType:discoveryInfo:session:",
                Fill(&["serviceType", "discoveryInfo", "session"]),
            ),
            ("start", Nothing),
            ("stop", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "MCBrowserViewController",
        parent: "UIViewController",
        properties: &[
            ("delegate", Weak),
            ("browser", Strong),
            ("serviceType", Copied),
            ("session", Strong),
            ("minimumNumberOfPeers", Kind::Whole(2)),
            ("maximumNumberOfPeers", Kind::Whole(8)),
        ],
        of_object: &[
            ("initWithServiceType:session:", Fill(&["serviceType", "session"])),
            ("initWithBrowser:session:", Fill(&["browser", "session"])),
            (
                "gamebridgeAnswerShown",
                Close("delegate", "browserViewControllerWasCancelled:", NIL),
            ),
        ],
        ..BARE
    },
    Described {
        name: "CBManager",
        // Unsupported.
        of_object: &[("state", Whole(2)), ("authorization", Whole(DENIED))],
        of_class: &[("authorization", Whole(DENIED))],
        ..BARE
    },
    Described {
        name: "CBCentralManager",
        parent: "CBManager",
        properties: &[("delegate", Weak)],
        of_class: &[("supportsFeatures:", Whole(NO))],
        of_object: &[
            ("initWithDelegate:queue:", Fill(&["delegate"])),
            ("initWithDelegate:queue:options:", Fill(&["delegate"])),
            ("isScanning", Whole(NO)),
            ("scanForPeripheralsWithServices:options:", Nothing),
            ("stopScan", Nothing),
            ("connectPeripheral:options:", Nothing),
            ("cancelPeripheralConnection:", Nothing),
            ("retrievePeripheralsWithIdentifiers:", EmptyList),
            ("retrieveConnectedPeripheralsWithServices:", EmptyList),
        ],
    },
    Described {
        name: "CBPeripheralManager",
        parent: "CBManager",
        properties: &[("delegate", Weak)],
        of_class: &[("authorizationStatus", Whole(DENIED))],
        of_object: &[
            ("initWithDelegate:queue:", Fill(&["delegate"])),
            ("initWithDelegate:queue:options:", Fill(&["delegate"])),
            ("isAdvertising", Whole(NO)),
            ("startAdvertising:", Nothing),
            ("stopAdvertising", Nothing),
            ("addService:", Nothing),
            ("removeService:", Nothing),
            ("removeAllServices", Nothing),
        ],
    },
];

const CLOUD: &[Described] = &[
    Described {
        name: "CKDatabase",
        of_object: &[
            (
                "fetchRecordWithID:completionHandler:",
                TellElsewhere(1, &[NIL, NOT_SIGNED_IN]),
            ),
            ("saveRecord:completionHandler:", TellElsewhere(1, &[NIL, NOT_SIGNED_IN])),
            (
                "deleteRecordWithID:completionHandler:",
                TellElsewhere(1, &[NIL, NOT_SIGNED_IN]),
            ),
            (
                "performQuery:inZoneWithID:completionHandler:",
                TellElsewhere(2, &[NIL, NOT_SIGNED_IN]),
            ),
            (
                "fetchAllSubscriptionsWithCompletionHandler:",
                TellElsewhere(0, &[NIL, NOT_SIGNED_IN]),
            ),
            (
                "saveSubscription:completionHandler:",
                TellElsewhere(1, &[NIL, NOT_SIGNED_IN]),
            ),
            ("addOperation:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CKContainer",
        properties: &[("containerIdentifier", Copied)],
        of_class: &[
            ("defaultContainer", Shared),
            ("containerWithIdentifier:", Make(&["containerIdentifier"])),
        ],
        of_object: &[
            // No account.
            (
                "accountStatusWithCompletionHandler:",
                TellElsewhere(0, &[Told::Whole(3), NIL]),
            ),
            ("privateCloudDatabase", SharedOf("CKDatabase")),
            ("publicCloudDatabase", SharedOf("CKDatabase")),
            ("sharedCloudDatabase", SharedOf("CKDatabase")),
            (
                "fetchUserRecordIDWithCompletionHandler:",
                TellElsewhere(0, &[NIL, NOT_SIGNED_IN]),
            ),
            (
                "requestApplicationPermission:completionHandler:",
                TellElsewhere(1, &[Told::Whole(DENIED), NOT_SIGNED_IN]),
            ),
            ("addOperation:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "CKRecordID",
        properties: &[("recordName", Copied), ("zoneID", Strong)],
        of_object: &[
            ("initWithRecordName:", Fill(&["recordName"])),
            ("initWithRecordName:zoneID:", Fill(&["recordName", "zoneID"])),
        ],
        ..BARE
    },
    Described {
        name: "CKQuery",
        properties: &[
            ("recordType", Copied),
            ("predicate", Copied),
            ("sortDescriptors", Copied),
        ],
        of_object: &[("initWithRecordType:predicate:", Fill(&["recordType", "predicate"]))],
        ..BARE
    },
];

const SEARCH: &[Described] = &[
    Described {
        name: "CSSearchableItemAttributeSet",
        properties: &[
            ("contentType", Copied),
            ("title", Copied),
            ("displayName", Copied),
            ("contentDescription", Copied),
            ("keywords", Copied),
            ("thumbnailData", Copied),
            ("thumbnailURL", Copied),
            ("relatedUniqueIdentifier", Copied),
            ("identifier", Copied),
        ],
        of_object: &[
            ("initWithItemContentType:", Fill(&["contentType"])),
            ("initWithContentType:", Itself),
        ],
        ..BARE
    },
    Described {
        name: "CSSearchableItem",
        properties: &[
            ("uniqueIdentifier", Copied),
            ("domainIdentifier", Copied),
            ("attributeSet", Strong),
            ("expirationDate", Copied),
        ],
        of_object: &[(
            "initWithUniqueIdentifier:domainIdentifier:attributeSet:",
            Fill(&["uniqueIdentifier", "domainIdentifier", "attributeSet"]),
        )],
        ..BARE
    },
    Described {
        name: "CSSearchableIndex",
        properties: &[("indexDelegate", Weak)],
        of_class: &[("defaultSearchableIndex", Shared), ("isIndexingAvailable", Whole(NO))],
        of_object: &[
            ("indexSearchableItems:completionHandler:", TellElsewhere(1, &[NIL])),
            (
                "deleteSearchableItemsWithIdentifiers:completionHandler:",
                TellElsewhere(1, &[NIL]),
            ),
            (
                "deleteSearchableItemsWithDomainIdentifiers:completionHandler:",
                TellElsewhere(1, &[NIL]),
            ),
            (
                "deleteAllSearchableItemsWithCompletionHandler:",
                TellElsewhere(0, &[NIL]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "INInteraction",
        properties: &[
            ("intent", Copied),
            ("intentResponse", Copied),
            ("identifier", Copied),
            ("groupIdentifier", Copied),
        ],
        of_class: &[
            ("deleteAllInteractionsWithCompletion:", TellElsewhere(0, &[NIL])),
            (
                "deleteInteractionsWithIdentifiers:completion:",
                TellElsewhere(1, &[NIL]),
            ),
        ],
        of_object: &[
            ("initWithIntent:response:", Fill(&["intent", "intentResponse"])),
            ("donateInteractionWithCompletion:", TellElsewhere(0, &[NIL])),
        ],
        ..BARE
    },
    Described {
        name: "BGTaskScheduler",
        of_class: &[("sharedScheduler", Shared)],
        of_object: &[
            ("registerForTaskWithIdentifier:usingQueue:launchHandler:", Whole(YES)),
            ("submitTaskRequest:error:", Whole(YES)),
            ("cancelTaskRequestWithIdentifier:", Nothing),
            ("cancelAllTaskRequests", Nothing),
            (
                "getPendingTaskRequestsWithCompletionHandler:",
                Tell(0, &[Told::EmptyList]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "BGTaskRequest",
        properties: &[("identifier", Copied), ("earliestBeginDate", Copied)],
        of_object: &[("initWithIdentifier:", Fill(&["identifier"]))],
        ..BARE
    },
    Described {
        name: "BGAppRefreshTaskRequest",
        parent: "BGTaskRequest",
        ..BARE
    },
    Described {
        name: "BGProcessingTaskRequest",
        parent: "BGTaskRequest",
        properties: &[
            ("requiresNetworkConnectivity", Flag(false)),
            ("requiresExternalPower", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "AAAttribution",
        of_class: &[("attributionTokenWithError:", Nothing)],
        ..BARE
    },
    Described {
        name: "SFSpeechRecognizer",
        properties: &[("delegate", Weak)],
        of_class: &[
            ("authorizationStatus", Whole(1)),
            ("requestAuthorization:", TellElsewhere(0, &[Told::Whole(1)])),
        ],
        of_object: &[
            ("isAvailable", Whole(NO)),
            ("supportsOnDeviceRecognition", Whole(NO)),
            ("initWithLocale:", Itself),
        ],
        ..BARE
    },
];

/// The way older games looked for players nearby, over Bluetooth.
const OLD_NEARBY: &[Described] = &[
    Described {
        name: "GKSession",
        properties: &[
            ("delegate", Weak),
            ("sessionID", Copied),
            ("displayName", Copied),
            ("sessionMode", Kind::Whole(0)),
            ("available", Flag(false)),
            ("disconnectTimeout", Kind::Real(20.0)),
        ],
        of_object: &[
            (
                "initWithSessionID:displayName:sessionMode:",
                Fill(&["sessionID", "displayName", "sessionMode"]),
            ),
            ("peerID", Text("1")),
            ("peersWithConnectionState:", EmptyList),
            ("displayNameForPeer:", Nothing),
            ("setDataReceiveHandler:withContext:", Nothing),
            ("sendData:toPeers:withDataMode:error:", Whole(NO)),
            ("sendDataToAllPeers:withDataMode:error:", Whole(NO)),
            ("connectToPeer:withTimeout:", Nothing),
            ("cancelConnectToPeer:", Nothing),
            ("acceptConnectionFromPeer:error:", Whole(NO)),
            ("denyConnectionFromPeer:", Nothing),
            ("disconnectPeerFromAllPeers:", Nothing),
            ("disconnectFromAllPeers", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "GKPeerPickerController",
        properties: &[("delegate", Weak), ("connectionTypesMask", Kind::Whole(1))],
        of_object: &[
            ("show", Close("delegate", "peerPickerControllerDidCancel:", NIL)),
            ("dismiss", Nothing),
            ("isVisible", Whole(NO)),
        ],
        ..BARE
    },
];

const WALLET: &[Described] = &[
    Described {
        name: "PKPaymentAuthorizationViewController",
        parent: "UIViewController",
        properties: &[("delegate", Weak)],
        of_class: &[
            ("canMakePayments", Whole(NO)),
            ("canMakePaymentsUsingNetworks:", Whole(NO)),
            ("canMakePaymentsUsingNetworks:capabilities:", Whole(NO)),
        ],
        // Apple gives nothing where paying is not possible.
        of_object: &[("initWithPaymentRequest:", Nothing)],
    },
    Described {
        name: "PKPassLibrary",
        of_class: &[
            ("isPassLibraryAvailable", Whole(NO)),
            ("isPaymentPassActivationAvailable", Whole(NO)),
        ],
        of_object: &[("passes", EmptyList), ("containsPass:", Whole(NO))],
        ..BARE
    },
    Described {
        name: "SKCloudServiceController",
        of_class: &[
            ("authorizationStatus", Whole(1)),
            ("requestAuthorization:", Tell(0, &[Told::Whole(1)])),
        ],
        of_object: &[(
            "requestCapabilitiesWithCompletionHandler:",
            Tell(0, &[NIL, Failure("SKErrorDomain", 6, "Permission denied")]),
        )],
        ..BARE
    },
    Described {
        name: "SKProductStorePromotionController",
        of_class: &[("defaultController", Shared)],
        of_object: &[
            (
                "fetchStorePromotionOrderWithCompletionHandler:",
                Tell(0, &[Told::EmptyList, NIL]),
            ),
            ("updateStorePromotionOrder:completionHandler:", Tell(1, &[NIL])),
            (
                "fetchStorePromotionVisibilityForProduct:completionHandler:",
                Tell(1, &[NIL, NIL]),
            ),
            (
                "updateStorePromotionVisibility:forProduct:completionHandler:",
                Tell(2, &[NIL]),
            ),
        ],
        ..BARE
    },
];

const PLACES: &[Described] = &[
    Described {
        name: "CLGeocoder",
        of_object: &[
            ("isGeocoding", Whole(NO)),
            ("cancelGeocode", Nothing),
            ("reverseGeocodeLocation:completionHandler:", Tell(1, &[NIL, NO_PLACES])),
            (
                "reverseGeocodeLocation:preferredLocale:completionHandler:",
                Tell(2, &[NIL, NO_PLACES]),
            ),
            ("geocodeAddressString:completionHandler:", Tell(1, &[NIL, NO_PLACES])),
        ],
        ..BARE
    },
    Described {
        name: "ARConfiguration",
        properties: &[
            ("worldAlignment", Kind::Whole(0)),
            ("lightEstimationEnabled", Flag(true)),
            ("providesAudioData", Flag(false)),
        ],
        of_class: &[
            ("isSupported", Whole(NO)),
            ("supportsFrameSemantics:", Whole(NO)),
            ("supportedVideoFormats", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "ARWorldTrackingConfiguration",
        parent: "ARConfiguration",
        properties: &[("planeDetection", Kind::Whole(0)), ("autoFocusEnabled", Flag(true))],
        ..BARE
    },
    Described {
        name: "AROrientationTrackingConfiguration",
        parent: "ARConfiguration",
        ..BARE
    },
    Described {
        name: "ARFaceTrackingConfiguration",
        parent: "ARConfiguration",
        ..BARE
    },
    Described {
        name: "ARImageTrackingConfiguration",
        parent: "ARConfiguration",
        ..BARE
    },
    Described {
        name: "ARSession",
        properties: &[("delegate", Weak), ("delegateQueue", Strong), ("configuration", Copied)],
        of_object: &[
            ("runWithConfiguration:", Fill(&["configuration"])),
            ("runWithConfiguration:options:", Fill(&["configuration"])),
            ("pause", Nothing),
            ("currentFrame", Nothing),
            ("addAnchor:", Nothing),
            ("removeAnchor:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "AVSpeechSynthesisVoice",
        properties: &[("language", Copied), ("identifier", Copied), ("name", Copied)],
        of_class: &[
            ("speechVoices", EmptyList),
            ("voiceWithLanguage:", Make(&["language"])),
            ("voiceWithIdentifier:", Nothing),
            ("currentLanguageCode", Text("en-US")),
        ],
        ..BARE
    },
    Described {
        name: "AVSpeechUtterance",
        properties: &[
            ("speechString", Copied),
            ("attributedSpeechString", Copied),
            ("voice", Strong),
            ("rate", Single(0.5)),
            ("pitchMultiplier", Single(1.0)),
            ("volume", Single(1.0)),
            ("preUtteranceDelay", Kind::Real(0.0)),
            ("postUtteranceDelay", Kind::Real(0.0)),
            ("prefersAssistiveTechnologySettings", Flag(false)),
        ],
        of_class: &[
            ("speechUtteranceWithString:", Make(&["speechString"])),
            (
                "speechUtteranceWithAttributedString:",
                Make(&["attributedSpeechString"]),
            ),
        ],
        of_object: &[
            ("initWithString:", Fill(&["speechString"])),
            ("initWithAttributedString:", Fill(&["attributedSpeechString"])),
        ],
        ..BARE
    },
    Described {
        name: "UIRefreshControl",
        parent: "UIControl",
        properties: &[("refreshing", Flag(false)), ("attributedTitle", Copied)],
        of_object: &[
            ("beginRefreshing", Set("refreshing", YES)),
            ("endRefreshing", Set("refreshing", NO)),
        ],
        ..BARE
    },
];
