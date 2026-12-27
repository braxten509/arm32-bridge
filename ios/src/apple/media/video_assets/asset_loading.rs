//! Loading an asset's values: when the load block runs and what each value's status is.
//!
//! Used by `super::tracks::register`.
//!
//! Uses the asset's tracks, the summary of a remote asset, game-fed loading, blocks and errors.
//!
//! Main parts, in order: loading the values, then their status.

use super::super::media::{load_failure, reload_summary, remote_url_of_asset};
use super::game_fed;
use super::tracks::{asset_tracks, DURATION_READ};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const KEY_VALUE_STATUS_LOADED: isize = 2;
const KEY_VALUE_STATUS_FAILED: isize = 3;

/// Loads asset tracks and invokes `handler` later on the main thread.
pub(super) extern "C" fn asset_load_values(this: Id, _selector: Sel, keys: Id, handler: usize) {
    if collections::array_items(keys)
        .into_iter()
        .any(|key| string::get(key) == "duration")
    {
        property_set(this, DURATION_READ, 1);
    }
    let remote = remote_url_of_asset(this).is_some();
    if !remote && !game_fed::is_game_fed(this) {
        asset_tracks(this);
        return done_blocks::tell(handler, &[]);
    }
    // The network or the game may take a while, and the game may need this thread meanwhile.
    let handler = block_copy(handler as *mut BlockHeader) as usize;
    game_fed::gather_then(this, move || {
        reload_summary(this);
        asset_tracks(this);
        done_blocks::tell(handler, &[]);
        block_release(handler as *mut BlockHeader);
    });
}

/// `AVKeyValueStatusLoaded`, or `Failed` with the network's error for a remote asset that did not load.
pub(super) extern "C" fn asset_status_of_value(this: Id, _selector: Sel, _key: Id, error: *mut Id) -> isize {
    let Some((domain, code, message)) = load_failure(this) else {
        return KEY_VALUE_STATUS_LOADED;
    };
    if !error.is_null() {
        let made = counted::autorelease(extras::error(domain, code, &message));
        unsafe { *error = made };
    }
    KEY_VALUE_STATUS_FAILED
}
