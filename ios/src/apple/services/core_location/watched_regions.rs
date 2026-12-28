//! The regions a game has location managers watch, and telling when the player crosses their edges.
//!
//! Used by `super::manager` and `super::tracking`, which keeps the list and calls `look_at_regions` on every
//! fix. Uses `super::regions` (the region objects) and `super::geometry`.
//!
//! Main parts, in order: starting and stopping, asking for a state, and looking at a new fix.

use super::authorization;
use super::geometry::meters_apart;
use super::regions;
use super::tracking::{all, latest, post, tell, tracked, watch, Watched};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;

/// The most places iOS watches for one app.
const MOST_REGIONS: usize = 20;
/// `CLRegionState`.
const STATE_UNKNOWN: usize = 0;
const STATE_INSIDE: usize = 1;
const STATE_OUTSIDE: usize = 2;

pub(super) fn regions() -> Vec<Id> {
    tracked().regions.iter().map(|watched| watched.region).collect()
}

/// Watches a region, in place of one with the same name; `false` when there is no room.
pub(super) fn watch_region(region: Id) -> bool {
    let name = regions::name_of(region);
    let others = regions();
    let same: Vec<Id> = others
        .into_iter()
        .filter(|&other| regions::name_of(other) == name)
        .collect();
    counted::keep(region);
    let dropped = {
        let mut tracked = tracked();
        let dropped: Vec<Id> = same
            .into_iter()
            .filter(|other| {
                let place = tracked.regions.iter().position(|watched| watched.region == *other);
                place.map(|place| tracked.regions.remove(place)).is_some()
            })
            .collect();
        if tracked.regions.len() >= MOST_REGIONS {
            drop(tracked);
            counted::release(region);
            return false;
        }
        tracked.regions.push(Watched { region, inside: None });
        dropped
    };
    dropped.into_iter().for_each(counted::release);
    watch();
    look_at_regions();
    true
}

pub(super) fn stop_region(region: Id) {
    let name = regions::name_of(region);
    for other in regions() {
        if regions::name_of(other) != name {
            continue;
        }
        let found = {
            let mut tracked = tracked();
            let place = tracked.regions.iter().position(|watched| watched.region == other);
            place.map(|place| tracked.regions.remove(place)).is_some()
        };
        if found {
            counted::release(other);
        }
    }
    watch();
}

/// Tells a manager which side of `region` the player is on.
pub(super) fn tell_state(manager: Id, region: Id) {
    let inside = latest()
        .filter(|_| authorization::allowed())
        .zip(regions::circle_of(region))
        .map(|(fix, (center, radius))| meters_apart(center, fix.at) <= radius);
    let state = match inside {
        Some(true) => STATE_INSIDE,
        Some(false) => STATE_OUTSIDE,
        None => STATE_UNKNOWN,
    };
    counted::keep(region);
    post(manager, move |delegate| {
        tell(
            delegate,
            "locationManager:didDetermineState:forRegion:",
            &[manager, state, region],
        );
        counted::release(region);
    });
}

/// Sees whether the player crossed the edge of a watched region.
pub(super) fn look_at_regions() {
    let Some(fix) = latest() else {
        return;
    };
    let watched: Vec<(Id, Option<bool>)> = tracked()
        .regions
        .iter()
        .map(|watched| (watched.region, watched.inside))
        .collect();
    for (region, before) in watched {
        let Some((center, radius)) = regions::circle_of(region) else {
            continue;
        };
        let inside = meters_apart(center, fix.at) <= radius;
        if before == Some(inside) {
            continue;
        }
        if let Some(watched) = tracked().regions.iter_mut().find(|watched| watched.region == region) {
            watched.inside = Some(inside);
        }
        // Where the player is when watching starts is no crossing.
        if before.is_none() {
            continue;
        }
        let (message, wanted) = if inside {
            ("locationManager:didEnterRegion:", "notifyOnEntry")
        } else {
            ("locationManager:didExitRegion:", "notifyOnExit")
        };
        if property_get(region, wanted) == Some(0) {
            continue;
        }
        let state = if inside { STATE_INSIDE } else { STATE_OUTSIDE };
        for manager in all() {
            counted::keep(region);
            post(manager, move |delegate| {
                // Stopped or forbidden meanwhile: nothing is told.
                let watched = tracked().regions.iter().any(|watched| watched.region == region);
                if watched && authorization::allowed() {
                    tell(delegate, message, &[manager, region]);
                    tell(
                        delegate,
                        "locationManager:didDetermineState:forRegion:",
                        &[manager, state, region],
                    );
                }
                counted::release(region);
            });
        }
    }
}
