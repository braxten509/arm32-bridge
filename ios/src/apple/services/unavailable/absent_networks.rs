//! Apple services this phone lacks, as tables: search, players nearby the old way, and wallet.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Each answers as an iPhone does where the player said no or the part is missing: "denied", "not
//! available", an empty list, or an error handed to the block. Error and status numbers are Apple's
//! documented ones.
//!
//! Main parts, in order: short names for the tables, `register`, and one table for each group.

use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fill, Itself, Nothing, Shared, Tell, TellElsewhere, Text, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, Kind, BARE};

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
pub(super) fn register() {
    for table in [SEARCH, OLD_NEARBY, WALLET] {
        describe(table);
    }
}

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
        name: "AAAttribution",
        of_class: &[("attributionTokenWithError:", Nothing)],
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
