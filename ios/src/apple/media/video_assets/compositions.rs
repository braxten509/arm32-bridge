//! `AVMutableComposition`: a film put together from the tracks of another one.
//!
//! Used by `crate::apple::services::newer::absent_media`, which names the composition classes and
//! then calls `register`. Uses `super::tracks` and `crate::apple::shared::{counted, properties}`.
//!
//! Main parts, in order: `register`, adding tracks and films, and the choice of the source film.

use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_held};
use crate::apple_objects::runtime::{self, Id, Sel};

use super::tracks::track_of;
use super::{ERROR_DOMAIN, ERROR_UNKNOWN};

/// Adds the methods that fill a composition to its classes.
pub(crate) fn register() {
    methods(
        runtime::class_named("AVMutableComposition"),
        &[
            ("addMutableTrackWithMediaType:preferredTrackID:", add_track as usize),
            ("insertTimeRange:ofAsset:atTime:error:", insert_film as usize),
        ],
    );
    methods(
        runtime::class_named("AVMutableCompositionTrack"),
        &[("insertTimeRange:ofTrack:atTime:error:", insert_track as usize)],
    );
}

extern "C" fn add_track(this: Id, _: Sel, kind: Id, _wanted_number: i32) -> Id {
    let class = runtime::class_named("AVMutableCompositionTrack");
    let track = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    runtime::send(track, "setMediaType:", &[kind]);
    property_set_held(track, "composition", this);
    counted::autorelease(track)
}

extern "C" fn insert_film(this: Id, _: Sel, _range: usize, film: Id, _start: usize, error: *mut Id) -> bool {
    show_film(this, film, error)
}

extern "C" fn insert_track(this: Id, _: Sel, _range: usize, track: Id, _start: usize, error: *mut Id) -> bool {
    let composition = property_get(this, "composition").unwrap_or(0) as Id;
    show_film(composition, track_of(track).map_or(0, |(film, _)| film), error)
}

/// Makes `composition` play the file of `film`, from its start and at its own speed.
///
/// Games (Unity's video player) use one to pick the picture and sound of a single film. Joining
/// different films can't be done here and fails.
fn show_film(composition: Id, film: Id, error: *mut Id) -> bool {
    let place = |asset: Id| property_get(asset, "url").unwrap_or(0) as Id;
    let (current, wanted) = (place(composition), place(film));
    let address = |url: Id| string::get(runtime::send(url, "absoluteString", &[]));
    let fits = composition != 0 && wanted != 0 && (current == 0 || address(current) == address(wanted));
    if !fits {
        crate::log!("AVMutableComposition: only one film can be shown, a second one was refused");
        if !error.is_null() {
            let reason = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, "The operation could not be completed");
            unsafe { *error = counted::autorelease(reason) };
        }
        return false;
    }
    property_set_held(composition, "url", wanted);
    // A film the game hands over itself comes from the same place.
    if let Some(loader) = property_get(film, "resourceLoader") {
        property_set_held(composition, "resourceLoader", loader as Id);
    }
    true
}
