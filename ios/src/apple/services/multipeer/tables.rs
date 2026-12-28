//! The classes of Multipeer Connectivity as they answer where there is no phone: nobody is ever found.
//!
//! Used by `super::register`; with a phone, the other parts of this folder take over what moves data.
//!
//! Main parts, in order: `register` and the table.

use crate::apple::shared::described::Answer::{Close, EmptyList, Fill, Nothing, Whole};
use crate::apple::shared::described::Kind::{Copied, Strong, Weak};
use crate::apple::shared::described::{add_coding, describe, Described, Kind, Told, BARE};

const NO: isize = 0;
const NIL: Told = Told::Whole(0);

pub(super) fn register() {
    describe(NEARBY);
    // Games keep their own player identifier from run to run.
    add_coding("MCPeerID");
}

const NEARBY: &[Described] = &[
    Described {
        name: "MCPeerID",
        properties: &[("displayName", Copied), ("peerIdentifier", Copied)],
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
];
