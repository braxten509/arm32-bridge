//! Fallback Objective-C type encodings for 32-bit guest blocks compiled without signatures.
//!
//! Used by `bridge::guest_send` when a 32-bit game sends a block to a host framework method.
//! Older Apple toolchains (GCC 4.2 and early LLVM-GCC 4.2) emitted blocks without
//! `BLOCK_HAS_SIGNATURE`, or with that bit set and a null descriptor signature pointer.
//!
//! Modern Clang blocks supply their own descriptor signature, so these entries are only
//! consulted when a block has none.
//!
//! Main parts, in order: `fallback_block_signature` mapping `(class_name, selector, argument_index)`
//! to the Apple C-string block encoding (argument index `2` is the first selector parameter).

use std::ffi::CStr;

/// Returns the expected block Objective-C type encoding for a framework method parameter, if known.
///
/// `argument_index` counts inside the full method encoding (`0` = `self`, `1` = `_cmd`, `2` = first
/// parameter). Only used when the guest block carries no non-empty descriptor signature of its own.
pub(super) fn fallback_block_signature(
    class_name: &str,
    selector: &str,
    argument_index: usize,
) -> Option<&'static CStr> {
    let signature = match (selector, argument_index) {
        ("addExecutionBlock:", 2)
        | ("addOperationWithBlock:", 2)
        | ("blockOperationWithBlock:", 2)
        | ("setCompletionBlock:", 2)
        | ("beginBackgroundTaskWithExpirationHandler:", 2)
        | ("presentViewController:animated:completion:", 4)
        | ("dismissViewControllerAnimated:completion:", 3)
        | ("animateWithDuration:animations:", 3)
        | ("animateWithDuration:animations:completion:", 3)
        | ("animateWithDuration:delay:options:animations:completion:", 5)
        | ("animateKeyframesWithDuration:delay:options:animations:completion:", 5)
        | (
            "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
            7,
        )
        | ("transitionWithView:duration:options:animations:completion:", 5)
        | ("transitionFromViewController:toViewController:duration:options:animations:completion:", 6)
        | ("performBatchUpdates:completion:", 2)
        | ("segueWithIdentifier:source:destination:performHandler:", 5)
        | ("loadValuesAsynchronouslyForKeys:completionHandler:", 3)
        | ("showBannerWithTitle:message:completionHandler:", 4)
        | ("showBannerWithTitle:message:duration:completionHandler:", 5) => c"v@?",

        ("animateWithDuration:animations:completion:", 4)
        | ("animateWithDuration:delay:options:animations:completion:", 6)
        | ("animateKeyframesWithDuration:delay:options:animations:completion:", 6)
        | (
            "animateWithDuration:delay:usingSpringWithDamping:initialSpringVelocity:options:animations:completion:",
            8,
        )
        | ("transitionWithView:duration:options:animations:completion:", 6)
        | ("transitionFromView:toView:duration:options:completion:", 6)
        | ("transitionFromViewController:toViewController:duration:options:animations:completion:", 7)
        | ("performBatchUpdates:completion:", 3)
        | ("requestAccessForMediaType:completionHandler:", 3)
        | ("seekToTime:completionHandler:", 3)
        | ("seekToTime:toleranceBefore:toleranceAfter:completionHandler:", 5)
        | ("seekToDate:completionHandler:", 3) => c"v@?c",

        ("setCompletionHandler:", 2) => c"v@?i",

        ("requestAccessToAccountsWithType:options:completion:", 4)
        | ("requestAccessToAccountsWithType:withCompletionHandler:", 3)
        | ("loadProductWithParameters:completionBlock:", 3) => c"v@?c@",

        ("queryActivityWithCompletionHandler:", 2) | ("queryPlayerGroupActivity:withCompletionHandler:", 3) => c"v@?i@",

        ("setPlayerStateUpdateHandler:", 2)
        | ("setInviteeResponseHandler:", 2)
        | ("setRecipientResponseHandler:", 2) => c"v@?@i",

        ("addObserverForName:object:queue:usingBlock:", 5)
        | ("authenticateWithCompletionHandler:", 2)
        | ("reportAchievementWithCompletionHandler:", 2)
        | ("reportAchievements:withCompletionHandler:", 3)
        | ("resetAchievementsWithCompletionHandler:", 2)
        | ("reportScoreWithCompletionHandler:", 2)
        | ("reportScores:withCompletionHandler:", 3)
        | ("addPlayersToMatch:matchRequest:completionHandler:", 4)
        | ("removeWithCompletionHandler:", 2)
        | ("endMatchInTurnWithMatchData:completionHandler:", 3)
        | ("saveCurrentTurnWithMatchData:completionHandler:", 3)
        | ("endTurnWithNextParticipant:matchData:completionHandler:", 4)
        | ("endTurnWithNextParticipants:turnTimeout:matchData:completionHandler:", 5)
        | ("participantQuitInTurnWithOutcome:nextParticipant:matchData:completionHandler:", 5)
        | ("participantQuitOutOfTurnWithOutcome:withCompletionHandler:", 3)
        | ("assetForURL:resultBlock:failureBlock:", 3 | 4)
        | ("groupForURL:resultBlock:failureBlock:", 3 | 4)
        | ("addAssetsGroupAlbumWithName:resultBlock:failureBlock:", 3 | 4)
        | ("enumerateGroupsWithTypes:usingBlock:failureBlock:", 4) => c"v@?@",

        ("setAuthenticateHandler:", 2)
        | ("setInviteHandler:", 2)
        | ("loadPlayersForIdentifiers:withCompletionHandler:", 3)
        | ("loadFriendsWithCompletionHandler:", 2)
        | ("loadFriendPlayersWithCompletionHandler:", 2)
        | ("loadDefaultLeaderboardIdentifierWithCompletionHandler:", 2)
        | ("loadAchievementsWithCompletionHandler:", 2)
        | ("loadAchievementDescriptionsWithCompletionHandler:", 2)
        | ("loadLeaderboardsWithCompletionHandler:", 2)
        | ("loadScoresWithCompletionHandler:", 2)
        | ("loadReceivedChallengesWithCompletionHandler:", 2)
        | ("loadMatchesWithCompletionHandler:", 2)
        | ("loadMatchDataWithCompletionHandler:", 2)
        | ("loadMatchWithID:withCompletionHandler:", 3)
        | ("findMatchForRequest:withCompletionHandler:", 3)
        | ("findPlayersForHostedMatchRequest:withCompletionHandler:", 3)
        | ("findPlayersForHostedRequest:withCompletionHandler:", 3)
        | ("matchForInvite:completionHandler:", 3)
        | ("writeImageDataToSavedPhotosAlbum:metadata:completionBlock:", 4)
        | ("writeImageToSavedPhotosAlbum:metadata:completionBlock:", 4)
        | ("writeImageToSavedPhotosAlbum:orientation:completionBlock:", 4)
        | ("writeVideoAtPathToSavedPhotosAlbum:completionBlock:", 3)
        | ("startAccelerometerUpdatesToQueue:withHandler:", 3)
        | ("startDeviceMotionUpdatesToQueue:withHandler:", 3)
        | ("startDeviceMotionUpdatesUsingReferenceFrame:toQueue:withHandler:", 4)
        | ("startGyroUpdatesToQueue:withHandler:", 3) => c"v@?@@",

        ("loadCategoriesWithCompletionHandler:", 2)
        | ("sendAsynchronousRequest:queue:completionHandler:", 4)
        | ("dataTaskWithURL:completionHandler:", 3)
        | ("dataTaskWithRequest:completionHandler:", 3)
        | ("downloadTaskWithURL:completionHandler:", 3)
        | ("downloadTaskWithRequest:completionHandler:", 3) => c"v@?@@@",

        ("enumerateObjectsUsingBlock:", 2) => {
            if matches!(class_name, "NSSet" | "NSMutableSet" | "NSCountedSet") {
                c"v@?@^c"
            } else {
                c"v@?@I^c"
            }
        }
        ("enumerateKeysAndObjectsUsingBlock:", 2) => c"v@?@@^c",
        ("enumerateIndexesUsingBlock:", 2) => c"v@?I^c",
        ("enumerateLinesUsingBlock:", 2) | ("enumerateGroupsWithTypes:usingBlock:failureBlock:", 3) => c"v@?@^c",
        ("indexOfObjectPassingTest:", 2) | ("indexesOfObjectsPassingTest:", 2) => c"c@?@I^c",
        ("objectsPassingTest:", 2) => c"c@?@^c",
        ("sortUsingComparator:", 2)
        | ("sortedArrayUsingComparator:", 2)
        | ("keysSortedByValueUsingComparator:", 2)
        | ("initWithKey:ascending:comparator:", 4)
        | ("sortDescriptorWithKey:ascending:comparator:", 4) => c"i@?@@",

        _ => return None,
    };
    Some(signature)
}
