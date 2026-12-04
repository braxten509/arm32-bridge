//! Game Center players, local player authentication, achievements, scores, and leaderboards.
//!
//! Used by `super::register` and `crate::apple::services::app` (via `ask_authenticate_handler_again`).
//! Uses `super` error/callback helpers, `crate::apple::shared::{counted, object, properties, stubs}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::apple::graphics::drawing`.
//!
//! Main parts, in order: placeholder-medal constants, `AUTHENTICATE_HANDLER` static, public
//! `ask_authenticate_handler_again`, `register`, local player authentication methods,
//! achievement/score properties, and placeholder achievement artwork synthesis.

use std::sync::{Mutex, OnceLock};

use super::{
    answer_later, class_error_only, class_nothing_then_error, class_one_object_then_signed_out,
    class_report_error_only, class_two_nothings_then_error, error_only, ignore_u64, nothing_then_error, offline_error,
    release_block,
};
use crate::apple::graphics::drawing::{make_image, Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach;

const PLACEHOLDER_MEDAL_SIDE: usize = 64;
const PLACEHOLDER_MEDAL_COLOR: [u8; 4] = [0x9a, 0x9a, 0x9a, 0xff];

/// The local player's authenticateHandler (a copy), kept as iOS 6 keeps it.
/// Read and copied under this lock, so another thread setting a new one
/// cannot let it go in between (Apple's atomic copy property).
static AUTHENTICATE_HANDLER: Mutex<usize> = Mutex::new(0);

/// Re-invokes a stored `authenticateHandler` when returning to the foreground.
///
/// Reports whether an authentication handler was registered and notified.
pub fn ask_authenticate_handler_again() -> bool {
    let handler = AUTHENTICATE_HANDLER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    answer_later(*handler, [0, offline_error(), 0]);
    *handler != 0
}

/// Registers `GKPlayer`, `GKLocalPlayer`, `GKAchievement`, `GKAchievementDescription`, `GKScore`,
/// and `GKLeaderboard`.
pub(super) fn register() {
    let player = define_class("GKPlayer", "NSObject", 8);
    class_methods(
        player,
        &[(
            "loadPlayersForIdentifiers:withCompletionHandler:",
            class_one_object_then_signed_out as usize,
        )],
    );

    let local = define_class("GKLocalPlayer", "GKPlayer", 8);
    class_methods(local, &[("localPlayer", local_player as usize)]);
    methods(
        local,
        &[
            ("isAuthenticated", stubs::return_false as usize),
            ("isUnderage", stubs::return_false as usize),
            ("playerID", stubs::return_nil as usize),
            ("alias", stubs::return_nil as usize),
            ("displayName", stubs::return_nil as usize),
            ("authenticateHandler", authenticate_handler as usize),
            ("setAuthenticateHandler:", set_authenticate_handler as usize),
            ("authenticateWithCompletionHandler:", error_only as usize),
            ("loadFriendsWithCompletionHandler:", nothing_then_error as usize),
            ("loadFriendPlayersWithCompletionHandler:", nothing_then_error as usize),
            (
                "loadDefaultLeaderboardIdentifierWithCompletionHandler:",
                nothing_then_error as usize,
            ),
            ("registerListener:", stubs::ignore_object as usize),
            ("unregisterListener:", stubs::ignore_object as usize),
            ("unregisterAllListeners", stubs::return_nothing as usize),
        ],
    );

    let achievement = define_class("GKAchievement", "NSObject", 8);
    class_methods(
        achievement,
        &[
            (
                "loadAchievementsWithCompletionHandler:",
                class_nothing_then_error as usize,
            ),
            ("resetAchievementsWithCompletionHandler:", class_error_only as usize),
            (
                "reportAchievements:withCompletionHandler:",
                class_report_error_only as usize,
            ),
        ],
    );
    methods(
        achievement,
        &[
            ("reportAchievementWithCompletionHandler:", error_only as usize),
            ("initWithIdentifier:", init_with_identifier as usize),
            ("identifier", identifier as usize),
            ("setIdentifier:", set_identifier as usize),
            ("percentComplete", percent_complete as usize),
            ("setPercentComplete:", set_percent_complete as usize),
            ("isCompleted", stubs::return_false as usize),
            ("showsCompletionBanner", stubs::return_false as usize),
            ("setShowsCompletionBanner:", stubs::ignore_bool as usize),
        ],
    );

    let description = define_class("GKAchievementDescription", "NSObject", 8);
    class_methods(
        description,
        &[
            (
                "loadAchievementDescriptionsWithCompletionHandler:",
                class_nothing_then_error as usize,
            ),
            (
                "placeholderCompletedAchievementImage",
                placeholder_achievement_image as usize,
            ),
        ],
    );

    let score = define_class("GKScore", "NSObject", 8);
    class_methods(
        score,
        &[("reportScores:withCompletionHandler:", class_report_error_only as usize)],
    );
    methods(
        score,
        &[
            ("reportScoreWithCompletionHandler:", error_only as usize),
            ("initWithCategory:", init_with_identifier as usize),
            ("initWithLeaderboardIdentifier:", init_with_identifier as usize),
            ("category", identifier as usize),
            ("setCategory:", set_identifier as usize),
            ("leaderboardIdentifier", identifier as usize),
            ("setLeaderboardIdentifier:", set_identifier as usize),
            ("value", score_value as usize),
            ("setValue:", set_score_value as usize),
            ("setContext:", ignore_u64 as usize),
            ("setShouldSetDefaultLeaderboard:", stubs::ignore_bool as usize),
        ],
    );

    let leaderboard = define_class("GKLeaderboard", "NSObject", 8);
    class_methods(
        leaderboard,
        &[
            (
                "loadLeaderboardsWithCompletionHandler:",
                class_nothing_then_error as usize,
            ),
            (
                "loadCategoriesWithCompletionHandler:",
                class_two_nothings_then_error as usize,
            ),
        ],
    );
    methods(
        leaderboard,
        &[("loadScoresWithCompletionHandler:", nothing_then_error as usize)],
    );
}

define_property!(identifier, set_identifier, "identifier", assign, 0);
define_property!(percent_complete, set_percent_complete, "percentComplete", f64, 0.0);

extern "C" fn local_player(_: Class, _: Sel) -> Id {
    static PLAYER: OnceLock<Id> = OnceLock::new();
    *PLAYER.get_or_init(|| runtime::alloc_instance(runtime::class_named("GKLocalPlayer")))
}

/// Copies and stores the iOS 6+ `authenticateHandler`, then reports offline status.
///
/// The getter returns the kept block and foreground return invokes it again while
/// nobody is signed in.
extern "C" fn set_authenticate_handler(_this: Id, _: Sel, handler: usize) {
    crate::log!("Game Center: sign-in asked for; answering 'not available'");
    let kept = if handler == 0 {
        0
    } else {
        mach::block_copy(handler as *mut _) as usize
    };
    let replaced = {
        let mut current = AUTHENTICATE_HANDLER
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        answer_later(kept, [0, offline_error(), 0]);
        std::mem::replace(&mut *current, kept)
    };
    // The handler it replaces is let go, as Apple's copy property setter does
    // (an answer still waiting holds its own copy), outside the lock: its
    // dispose may run game code.
    release_block(replaced);
}

extern "C" fn authenticate_handler(_this: Id, _: Sel) -> usize {
    *AUTHENTICATE_HANDLER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Initializer storing the single identifier object passed to achievements or scores.
extern "C" fn init_with_identifier(this: Id, _: Sel, value: Id) -> Id {
    property_set(this, "identifier", value as u64);
    this
}

extern "C" fn score_value(this: Id, _: Sel) -> i64 {
    property_get(this, "value").unwrap_or(0) as i64
}

extern "C" fn set_score_value(this: Id, _: Sel, value: i64) {
    property_set(this, "value", value as u64);
}

/// Synthesizes a 64-point gray medal circle for `+placeholderCompletedAchievementImage`.
extern "C" fn placeholder_achievement_image(_: Class, _: Sel) -> Id {
    let mut data = vec![0u8; PLACEHOLDER_MEDAL_SIDE * PLACEHOLDER_MEDAL_SIDE * 4];
    let middle = PLACEHOLDER_MEDAL_SIDE as f64 / 2.0;
    for y in 0..PLACEHOLDER_MEDAL_SIDE {
        for x in 0..PLACEHOLDER_MEDAL_SIDE {
            let (delta_x, delta_y) = (x as f64 + 0.5 - middle, y as f64 + 0.5 - middle);
            if delta_x * delta_x + delta_y * delta_y <= (middle - 1.0) * (middle - 1.0) {
                data[(y * PLACEHOLDER_MEDAL_SIDE + x) * 4..][..4].copy_from_slice(&PLACEHOLDER_MEDAL_COLOR);
            }
        }
    }
    let picture = make_image(Bitmap {
        width: PLACEHOLDER_MEDAL_SIDE,
        height: PLACEHOLDER_MEDAL_SIDE,
        bits_per_pixel: 32,
        bytes_per_row: PLACEHOLDER_MEDAL_SIDE * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data,
    });
    let image = runtime::send(runtime::class_named("UIImage"), "imageWithCGImage:", &[picture]);
    counted::release(picture);
    image
}
