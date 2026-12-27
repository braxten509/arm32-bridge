//! What a film consists of, asked for the newer way: the answer comes to a block, once it is known.
//!
//! Used by `super::register`. Uses `super::{game_fed, tracks}`, `crate::apple::shared::{done_blocks, object}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `answer`, and the methods.

use super::{asset_metadata, game_fed};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Traits a track can be picked by; a picture can be seen, a sound heard, and subtitles read.
const CAN_BE_SEEN: &str = "AVMediaCharacteristicVisual";
const CAN_BE_HEARD: &str = "AVMediaCharacteristicAudible";
const CAN_BE_READ: &str = "AVMediaCharacteristicLegible";
const PICTURE: &str = "vide";
const SOUND: &str = "soun";
const SUBTITLE: &str = "sbtl";

pub(super) fn register() {
    for class in ["AVAsset", "AVMutableComposition"] {
        methods(
            runtime::class_named(class),
            &[
                ("tracksWithMediaCharacteristic:", with_trait as usize),
                ("loadTracksWithMediaType:completionHandler:", load_of_type as usize),
                (
                    "loadTracksWithMediaCharacteristic:completionHandler:",
                    load_with_trait as usize,
                ),
                ("loadTrackWithTrackID:completionHandler:", load_with_number as usize),
                ("loadMetadataForFormat:completionHandler:", load_metadata_of as usize),
                (
                    "loadMediaSelectionGroupForMediaCharacteristic:completionHandler:",
                    load_group_of as usize,
                ),
            ],
        );
    }
    methods(
        runtime::class_named("AVAssetTrack"),
        &[("hasMediaCharacteristic:", has_trait as usize)],
    );
}

/// Gives the block what `find` finds in the film, on another thread, as soon as the film is here.
fn answer(asset: Id, block: usize, find: impl FnOnce() -> Id + Send + 'static) {
    let Some(done) = DoneBlock::new(block, &[]) else { return };
    counted::retain(asset);
    game_fed::gather_then(asset, move || {
        done_blocks::run(0, move || {
            done.give(&[find(), 0]);
            counted::release(asset);
        });
    });
}

fn type_of(trait_name: Id) -> &'static str {
    match string::get(trait_name).as_str() {
        CAN_BE_SEEN | "public.visual" | "AVMediaCharacteristicFrameBased" => PICTURE,
        CAN_BE_HEARD | "public.audible" => SOUND,
        CAN_BE_READ | "public.legible" => SUBTITLE,
        _ => "",
    }
}

fn tracks_of_type(asset: Id, kind: &str) -> Id {
    if kind.is_empty() {
        return collections::array_autoreleased(&[]);
    }
    if kind == SUBTITLE {
        let mut combined = collections::array_items(runtime::send(
            asset,
            "tracksWithMediaType:",
            &[counted::autorelease(string::make("sbtl"))],
        ));
        combined.extend(collections::array_items(runtime::send(
            asset,
            "tracksWithMediaType:",
            &[counted::autorelease(string::make("text"))],
        )));
        return collections::array_autoreleased(&combined);
    }
    runtime::send(
        asset,
        "tracksWithMediaType:",
        &[counted::autorelease(string::make(kind))],
    )
}

extern "C" fn with_trait(this: Id, _: Sel, trait_name: Id) -> Id {
    tracks_of_type(this, type_of(trait_name))
}

extern "C" fn has_trait(track: Id, _: Sel, trait_name: Id) -> bool {
    let kind = string::get(runtime::send(track, "mediaType", &[]));
    let expected = type_of(trait_name);
    if expected == SUBTITLE {
        matches!(kind.as_str(), "sbtl" | "text" | "clcp")
    } else {
        !kind.is_empty() && kind == expected
    }
}

extern "C" fn load_of_type(this: Id, _: Sel, kind: Id, block: usize) {
    let kind = string::get(kind);
    answer(this, block, move || tracks_of_type(this, &kind));
}

extern "C" fn load_with_trait(this: Id, _: Sel, trait_name: Id, block: usize) {
    let kind = type_of(trait_name);
    answer(this, block, move || tracks_of_type(this, kind));
}

extern "C" fn load_with_number(this: Id, _: Sel, number: i32, block: usize) {
    answer(this, block, move || {
        runtime::send(this, "trackWithTrackID:", &[number as usize])
    });
}

extern "C" fn load_metadata_of(this: Id, _: Sel, format: Id, block: usize) {
    let format_text = string::get(format);
    answer(this, block, move || {
        let format_id = counted::autorelease(string::make(&format_text));
        asset_metadata::metadata_items_for_format(this, format_id)
    });
}

extern "C" fn load_group_of(this: Id, _: Sel, trait_name: Id, block: usize) {
    let characteristic = string::get(trait_name);
    answer(this, block, move || {
        let name = counted::autorelease(string::make(&characteristic));
        runtime::send(this, "mediaSelectionGroupForMediaCharacteristic:", &[name])
    });
}
