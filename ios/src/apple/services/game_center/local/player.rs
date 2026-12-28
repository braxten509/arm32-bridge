//! The signed-in local player: sign-in, names and numbers, friends (none), and the proof of who one is.
//!
//! Used by `super::start` and, for sign-in, by the signed-out `authenticateHandler` of
//! `super::super::player`. Uses `super::identity`, `shared::{counted, object}` and the run loop.
//!
//! Sign-in needs no screen: the handler is called soon after, on the main thread, with nothing, and again
//! each time the game comes back to the front. A server's check of the player can't be signed here.
//!
//! Main parts, in order: `install`, `sign_in`, the player's values, the lists of players, and the proof.

use std::sync::atomic::{AtomicBool, Ordering};

use super::super::answered_at_once;
use super::identity::identity;
use super::{failure, items, list, text, words};
use crate::apple::core_data::foundation;
use crate::apple::core_data::run_loop::later::{call_block_later, later};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const CHANGED: &str = "GKPlayerAuthenticationDidChangeNotificationName";
/// `GKFriendsAuthorizationStatusAuthorized`.
const FRIENDS_AUTHORIZED: usize = 3;

static AUTHENTICATED: AtomicBool = AtomicBool::new(false);

pub(super) fn authenticated() -> bool {
    AUTHENTICATED.load(Ordering::SeqCst)
}

pub(super) fn install() {
    let player = runtime::class_named("GKPlayer");
    methods(
        player,
        &[
            ("playerID", player_id as usize),
            ("gamePlayerID", game_player_id as usize),
            ("teamPlayerID", team_player_id as usize),
            ("alias", alias as usize),
            ("displayName", display_name as usize),
            ("scopedIDsArePersistent", ids_persist as usize),
            ("loadPhotoForSize:withCompletionHandler:", no_photo as usize),
        ],
    );
    class_methods(
        player,
        &[("loadPlayersForIdentifiers:withCompletionHandler:", players as usize)],
    );
    methods(
        runtime::class_named("GKLocalPlayer"),
        &[
            ("isAuthenticated", is_authenticated as usize),
            ("isMultiplayerGamingRestricted", stubs::return_true as usize),
            ("isPersonalizedCommunicationRestricted", stubs::return_true as usize),
            ("authenticateWithCompletionHandler:", authenticate_old as usize),
            ("friends", no_friends as usize),
            ("loadFriendsWithCompletionHandler:", empty_answer as usize),
            ("loadFriendPlayersWithCompletionHandler:", empty_answer as usize),
            ("loadFriends:", load_friends as usize),
            ("loadRecentPlayersWithCompletionHandler:", empty_answer as usize),
            ("loadChallengableFriendsWithCompletionHandler:", empty_answer as usize),
            (
                "loadFriendsWithIdentifiers:completionHandler:",
                empty_answer_after as usize,
            ),
            ("loadFriendsAuthorizationStatus:", friends_status as usize),
            (
                "generateIdentityVerificationSignatureWithCompletionHandler:",
                no_signature as usize,
            ),
            ("fetchItemsForIdentityVerificationSignature:", no_signature as usize),
            (
                "presentFriendRequestCreatorFromViewController:error:",
                no_friend_request as usize,
            ),
        ],
    );
}

fn local_player() -> Id {
    runtime::send(runtime::class_named("GKLocalPlayer"), "localPlayer", &[])
}

/// Calls a block with up to two words later on the main thread, after `before` has run there.
fn call_after(
    block: usize,
    before: impl FnOnce() + Send + 'static,
    arguments: impl FnOnce() -> [usize; 2] + Send + 'static,
) {
    let block = if block == 0 {
        0
    } else {
        block_copy(block as *mut _) as usize
    };
    later(move || {
        before();
        if block == 0 {
            return;
        }
        // Made here, so that they live in this turn's pool.
        let arguments = arguments();
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, arguments[0], arguments[1]);
        block_release(block as *mut _);
    });
}

fn become_signed_in() {
    if !AUTHENTICATED.swap(true, Ordering::SeqCst) {
        foundation::post(CHANGED, local_player(), 0);
    }
}

/// Signs the player in, soon, and tells the game's `authenticateHandler` (no screen, no error), unless the
/// game has let go of that handler by then.
pub(in super::super) fn sign_in(handler: usize) {
    if handler == 0 {
        return;
    }
    let handler = block_copy(handler as *mut _) as usize;
    later(move || {
        if super::super::player::is_authenticate_handler(handler) {
            become_signed_in();
            let header = handler as *const BlockHeader;
            // SAFETY: the handler takes a screen to show and an error: neither.
            let invoke: extern "C" fn(usize, usize, usize) = unsafe { std::mem::transmute((*header).invoke) };
            invoke(handler, 0, 0);
        }
        block_release(handler as *mut _);
    });
}

extern "C" fn authenticate_old(_: Id, _: Sel, handler: usize) {
    // `(NSError *)`: nil.
    call_after(handler, become_signed_in, || [0, 0]);
}

extern "C" fn is_authenticated(_: Id, _: Sel) -> bool {
    authenticated()
}

/// Whether this is the player signed in here. Every other player, and this one before signing in,
/// answers as when nobody is signed in.
fn signed_in_here(this: Id) -> bool {
    this == local_player() && authenticated()
}

/// A value of the signed-in player, else what there is without one.
fn own(this: Id, value: impl FnOnce() -> Id, otherwise: impl FnOnce() -> Id) -> Id {
    if signed_in_here(this) {
        value()
    } else {
        otherwise()
    }
}

extern "C" fn player_id(this: Id, _: Sel) -> Id {
    own(this, || text(&identity().old), || 0)
}

extern "C" fn game_player_id(this: Id, _: Sel) -> Id {
    own(
        this,
        || text(&identity().game),
        || text(super::super::UNSIGNED_GAME_PLAYER_ID),
    )
}

extern "C" fn team_player_id(this: Id, _: Sel) -> Id {
    own(
        this,
        || text(&identity().team),
        || text(super::super::UNSIGNED_TEAM_PLAYER_ID),
    )
}

extern "C" fn alias(this: Id, _: Sel) -> Id {
    own(this, || text(&identity().name), || text("Unknown"))
}

extern "C" fn display_name(this: Id, _: Sel) -> Id {
    own(this, || text(&identity().name), || 0)
}

extern "C" fn ids_persist(this: Id, _: Sel) -> bool {
    signed_in_here(this)
}

/// There is no picture of the player.
extern "C" fn no_photo(_: Id, _: Sel, _size: isize, handler: usize) {
    call_after(handler, || {}, || [0, failure(super::PLAYER_PHOTO_FAILURE) as usize]);
}

extern "C" fn players(_: Class, _: Sel, identifiers: Id, handler: usize) {
    let asked: Vec<String> = items(identifiers).into_iter().map(words).collect();
    let player = identity();
    let known = asked
        .iter()
        .any(|one| [&player.old, &player.game, &player.team].contains(&one));
    call_after(
        handler,
        || {},
        move || {
            let found: Vec<Id> = known.then(local_player).into_iter().collect();
            [list(&found) as usize, 0]
        },
    );
}

extern "C" fn no_friends(this: Id, _: Sel) -> Id {
    own(this, || list(&[]), || 0)
}

/// A list of players: empty, or the error of one asked before signing in.
fn answer_nobody(handler: usize) {
    call_after(
        handler,
        || {},
        || match super::too_early() {
            Some(error) => [0, error as usize],
            None => [list(&[]) as usize, 0],
        },
    );
}

extern "C" fn empty_answer(_: Id, _: Sel, handler: usize) {
    answer_nobody(handler);
}

extern "C" fn load_friends(_: Id, _: Sel, handler: usize) {
    match answered_at_once::description_missing() {
        Some(error) => answered_at_once::answer_now(handler, 0, error),
        None => answer_nobody(handler),
    }
}

extern "C" fn empty_answer_after(_: Id, _: Sel, _identifiers: Id, handler: usize) {
    answer_nobody(handler);
}

extern "C" fn friends_status(_: Id, _: Sel, handler: usize) {
    call_block_later(handler, [FRIENDS_AUTHORIZED, 0, 0]);
}

/// What a game's server would check the player with can't be signed here: only the error, never a made-up
/// signature. The block takes an address, a signature, salt, a time, and the error.
extern "C" fn no_signature(_: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let block = block_copy(block as *mut _) as usize;
    later(move || {
        let error = failure(super::COMMUNICATIONS_FAILURE);
        let header = block as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id, u64, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, 0, 0, 0, 0, error);
        block_release(block as *mut _);
    });
}

extern "C" fn no_friend_request(_: Id, _: Sel, _controller: Id, error: *mut Id) -> bool {
    if !error.is_null() {
        // SAFETY: where the game wants the error.
        unsafe { *error = failure(super::FRIEND_REQUEST_NOT_AVAILABLE) };
    }
    false
}
