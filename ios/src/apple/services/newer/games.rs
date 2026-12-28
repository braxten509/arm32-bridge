//! `GKLocalPlayer`'s newer methods: a player who isn't signed in, as Game Center needs Apple's servers.
//!
//! Used by `super::register`. Uses `shared::{described, object}`, `services::extras`, `apple_system::mach`
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, and the proof of who a player is.

use crate::apple::screens::controls::later;
use crate::apple::services::extras;
use crate::apple::services::game_center::{UNSIGNED_GAME_PLAYER_ID, UNSIGNED_TEAM_PLAYER_ID};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Sent, Tell, Text, Whole as Number};
use crate::apple::shared::described::Told::{Failure, Whole as Says};
use crate::apple::shared::described::{extend, Described, Told, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const DOMAIN: &str = "GKErrorDomain";
/// `GKErrorNotAuthenticated`.
const NOT_SIGNED_IN: isize = 6;
const WHY: &str = "The requested operation could not be completed because local player has not been authenticated.";
const REFUSED: Told = Failure(DOMAIN, NOT_SIGNED_IN, WHY);
/// Nothing, and the error why.
const NOTHING: &[Told] = &[Says(0), REFUSED];

const PLAYERS: &[Described] = &[
    Described {
        name: "GKPlayer",
        of_object: &[
            ("gamePlayerID", Text(UNSIGNED_GAME_PLAYER_ID)),
            ("teamPlayerID", Text(UNSIGNED_TEAM_PLAYER_ID)),
            ("scopedIDsArePersistent", Number(0)),
            ("loadPhotoForSize:withCompletionHandler:", Tell(1, NOTHING)),
        ],
        ..BARE
    },
    Described {
        name: "GKLocalPlayer",
        of_class: &[("local", Sent("GKLocalPlayer", "localPlayer"))],
        of_object: &[
            ("isMultiplayerGamingRestricted", Number(0)),
            ("isPersonalizedCommunicationRestricted", Number(0)),
            ("isPresentingFriendRequestViewController", Number(0)),
            ("loadFriendsWithIdentifiers:completionHandler:", Tell(1, NOTHING)),
            ("loadFriendsAuthorizationStatus:", Tell(0, NOTHING)),
            ("loadRecentPlayersWithCompletionHandler:", Tell(0, NOTHING)),
            ("loadChallengableFriendsWithCompletionHandler:", Tell(0, NOTHING)),
            (
                "loadDefaultLeaderboardIdentifierWithCompletionHandler:",
                Tell(0, NOTHING),
            ),
            (
                "setDefaultLeaderboardIdentifier:completionHandler:",
                Tell(1, &[REFUSED]),
            ),
            ("fetchSavedGamesWithCompletionHandler:", Tell(0, NOTHING)),
            // Deleting needs no player: there is nothing to delete, and no error.
            ("deleteSavedGamesWithName:completionHandler:", Tell(1, &[Says(0)])),
            (
                "resolveConflictingSavedGames:withData:completionHandler:",
                Tell(2, NOTHING),
            ),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    extend(PLAYERS);
    methods(
        runtime::class_named("GKLocalPlayer"),
        &[
            (
                "generateIdentityVerificationSignatureWithCompletionHandler:",
                no_signature as usize,
            ),
            ("fetchItemsForIdentityVerificationSignature:", no_signature as usize),
        ],
    );
}

/// What a game's server would check a player with: an address, a signature, salt, a time, and here only the error.
extern "C" fn no_signature(_: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let block = block_copy(block as *mut _) as usize;
    later(move || {
        let error = extras::error(DOMAIN, NOT_SIGNED_IN, WHY);
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id, u64, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, 0, 0, 0, 0, error);
        counted::release(error);
        block_release(block as *mut _);
    });
}
