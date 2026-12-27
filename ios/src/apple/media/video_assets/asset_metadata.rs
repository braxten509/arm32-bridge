//! Asset and track metadata reading, `AVMetadataItem` extensions, `AVMetadataItemFilter`, and track details.
//!
//! Used by `super::{later_answers, mod}` to populate `AVAsset` and `AVAssetTrack` metadata,
//! `trackGroups`, `segments`, language codes, and `AVMetadataItem` async loading and filtering.
//!
//! Uses `super::{movie_header, segments, tracks}`, `crate::apple::core_data`,
//! `crate::apple::graphics::geometry`, `crate::apple::media::core_video`, and `crate::apple::shared`.
//!
//! Main parts, in order: constants and `AVMetadataItemFilter`, `register`, `AVMetadataItem`
//! enhancements, `AVAsset` metadata/property handlers, and `AVAssetTrack` detail handlers.

use std::collections::BTreeMap;

use super::metadata_loading::{self, item_load_values, item_status_of_value, item_with_loading_handler};
use super::movie_header::{
    parse_moov_details, read_moov_from_path, scan_fragments_path, segments_from_detail, TrackDetail,
};
use super::movie_metadata::{common_key_for, read_file_metadata};
use super::segments::{make_track_group, make_track_segment, map_track_time, segment_index_for_time};
use super::tracks::{asset_path, asset_tracks, least_frame_duration, track_of};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{self, Transform};
use crate::apple::media::core_video::{CmTime, CmTimeMapping};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Strict allow-list of non-identifying playback/technical identifiers preserved by
/// `AVMetadataItemFilter metadataItemFilterForSharing`.
const SHARING_ALLOWED_IDENTIFIERS: [&str; 8] = [
    "mdta/com.apple.quicktime.live-photo.auto",
    "mdta/com.apple.quicktime.live-photo.vitality-score",
    "mdta/com.apple.quicktime.live-photo.vitality-scoring-version",
    "mdta/com.apple.quicktime.still-image-time",
    "mdta/com.apple.quicktime.video-orientation",
    "mdta/com.apple.quicktime.spatial-format-version",
    "mdta/com.apple.quicktime.camera.focal_length.35mm_equivalent",
    "mdta/com.apple.quicktime.camera.lens_model",
];
/// Non-identifying commerce/format common keys preserved by the sharing filter.
const SHARING_ALLOWED_COMMON_KEYS: [&str; 4] = ["type", "format", "language", "copyrights"];

struct FilterState {
    sharing: bool,
}

static METADATA_FILTERS: Kind<FilterState> = Kind::new("AVMetadataItemFilter");

/// Registers `AVMetadataItemFilter`, `AVMetadataItem` async/filtering methods, and extended
/// `AVAsset` / `AVAssetTrack` metadata, segment, and track-group accessors.
pub(super) fn register() {
    METADATA_FILTERS.define();
    class_methods(
        METADATA_FILTERS.class(),
        &[("metadataItemFilterForSharing", filter_for_sharing as usize)],
    );

    let metadata_item = runtime::class_named("AVMetadataItem");
    metadata_loading::register(metadata_item);
    class_methods(
        metadata_item,
        &[
            (
                "metadataItemWithPropertiesOfMetadataItem:valueLoadingHandler:",
                item_with_loading_handler as usize,
            ),
            (
                "metadataItemsFromArray:filteredByMetadataItemFilter:",
                filter_by_metadata_filter as usize,
            ),
            (
                "metadataItemsFromArray:filteredAndSortedAccordingToPreferredLanguages:",
                filter_by_languages as usize,
            ),
        ],
    );
    methods(
        metadata_item,
        &[
            ("statusOfValueForKey:error:", item_status_of_value as usize),
            (
                "loadValuesAsynchronouslyForKeys:completionHandler:",
                item_load_values as usize,
            ),
            ("commonKey", item_common_key as usize),
            ("keySpace", item_key_space as usize),
            ("key", item_key as usize),
            ("identifier", item_identifier as usize),
        ],
    );

    let asset = runtime::class_named("AVAsset");
    methods(
        asset,
        &[
            ("metadata", asset_metadata as usize),
            ("commonMetadata", asset_common_metadata as usize),
            ("availableMetadataFormats", asset_metadata_formats as usize),
            ("metadataForFormat:", asset_metadata_for_format as usize),
            ("creationDate", asset_creation_date as usize),
            ("lyrics", asset_lyrics as usize),
            ("availableChapterLocales", asset_empty_array as usize),
            (
                "chapterMetadataGroupsWithTitleLocale:containingItemsWithCommonKeys:",
                asset_chapters_locale as usize,
            ),
            (
                "chapterMetadataGroupsBestMatchingPreferredLanguages:",
                asset_chapters_languages as usize,
            ),
            ("trackGroups", asset_track_groups as usize),
            ("preferredRate", asset_preferred_rate as usize),
            ("preferredVolume", asset_preferred_volume as usize),
            ("preferredTransform", asset_preferred_transform as usize),
            ("minimumTimeOffsetFromLive", asset_invalid_time as usize),
            ("overallDurationHint", asset_invalid_time as usize),
            ("providesPreciseDurationAndTiming", asset_true as usize),
            ("hasProtectedContent", asset_false as usize),
            ("canContainFragments", asset_can_contain_fragments as usize),
            ("containsFragments", asset_contains_fragments as usize),
            ("isExportable", asset_is_readable_flag as usize),
            ("isComposable", asset_is_readable_flag as usize),
            ("isCompatibleWithSavedPhotosAlbum", asset_false as usize),
            ("isCompatibleWithAirPlayVideo", asset_false as usize),
        ],
    );

    let track = runtime::class_named("AVAssetTrack");
    methods(
        track,
        &[
            ("segments", track_segments as usize),
            ("segmentForTrackTime:", track_segment_for_time as usize),
            (
                "samplePresentationTimeForTrackTime:",
                track_sample_presentation_time as usize,
            ),
            ("isDecodable", asset_true as usize),
            ("isSelfContained", asset_true as usize),
            ("totalSampleDataLength", track_total_sample_bytes as usize),
            ("mediaCharacteristics", track_characteristics as usize),
            ("languageCode", track_language_code as usize),
            ("extendedLanguageTag", track_extended_language_tag as usize),
            ("preferredVolume", track_preferred_volume as usize),
            ("hasAudioSampleDependencies", asset_false as usize),
            ("minFrameDuration", track_min_frame_duration as usize),
            ("requiresFrameReordering", track_requires_reordering as usize),
            ("commonMetadata", asset_empty_array as usize),
            ("metadata", asset_empty_array as usize),
            ("availableMetadataFormats", asset_empty_array as usize),
            ("metadataForFormat:", asset_metadata_for_format as usize),
            ("availableTrackAssociationTypes", asset_empty_array as usize),
            ("associatedTracksOfType:", track_associated_tracks as usize),
            ("canProvideSampleCursors", asset_false as usize),
            ("statusOfValueForKey:error:", item_status_of_value as usize),
            (
                "loadValuesAsynchronouslyForKeys:completionHandler:",
                item_load_values as usize,
            ),
        ],
    );
}

/// Returns metadata items for `asset` matching `format`, used by `later_answers.rs`.
pub(super) fn metadata_items_for_format(asset: Id, format: Id) -> Id {
    asset_metadata_for_format(asset, 0, format)
}

fn format_for_key_space(key_space: &str) -> &'static str {
    match key_space {
        "mdta" => "com.apple.quicktime.mdta",
        "udta" => "com.apple.quicktime.udta",
        "itsk" => "com.apple.itunes",
        "org.id3" => "org.id3",
        "uiso" => "org.mp4ra",
        _ => "com.apple.quicktime.mdta",
    }
}

fn parsed_items_for_asset(asset: Id) -> Vec<Id> {
    if asset == 0 {
        return Vec::new();
    }
    if let Some(cached) = property_get(asset, "parsedMetadataItems") {
        return collections::array_items(cached as Id);
    }
    let Some(path) = asset_path(asset) else {
        return Vec::new();
    };
    let parsed = read_file_metadata(&path);
    let mut created = Vec::with_capacity(parsed.len());
    for entry in parsed {
        let item = runtime::send(runtime::class_named("AVMutableMetadataItem"), "metadataItem", &[]);
        let space = counted::autorelease(string::make(&entry.key_space));
        let key = counted::autorelease(string::make(&entry.key));
        let identifier = counted::autorelease(string::make(&entry.identifier));
        let value = counted::autorelease(string::make(&entry.value_text));
        runtime::send(item, "setKeySpace:", &[space]);
        runtime::send(item, "setKey:", &[key]);
        runtime::send(item, "setIdentifier:", &[identifier]);
        runtime::send(item, "setValue:", &[value]);
        if let Some(common) = entry.common_key {
            let common_id = counted::autorelease(string::make(&common));
            runtime::send(item, "setCommonKey:", &[common_id]);
        }
        if let Some(language) = entry.language_tag {
            let language_id = counted::autorelease(string::make(&language));
            runtime::send(item, "setExtendedLanguageTag:", &[language_id]);
        }
        created.push(item);
    }
    let array = collections::array_from(&created);
    property_set_object(asset, "parsedMetadataItems", array);
    counted::release(array);
    collections::array_items(property_get(asset, "parsedMetadataItems").unwrap_or(0) as Id)
}

fn track_detail_for(track: Id) -> Option<(u32, TrackDetail)> {
    let (asset, info) = track_of(track)?;
    let path = asset_path(asset)?;
    let moov = read_moov_from_path(&path)?;
    let (movie_scale, details) = parse_moov_details(&moov);
    let detail = details.into_iter().find(|entry| entry.track_id == info.id)?;
    Some((movie_scale, detail))
}

fn track_mappings_for(track: Id) -> Vec<CmTimeMapping> {
    if let Some((movie_scale, detail)) = track_detail_for(track) {
        return segments_from_detail(&detail, movie_scale);
    }
    let Some((_, info)) = track_of(track) else {
        return Vec::new();
    };
    let scale = info.timescale.max(1);
    let range = crate::apple::media::core_video::CmTimeRange {
        start: CmTime::new(0, scale),
        duration: CmTime::new(info.duration.max(0), scale),
    };
    vec![CmTimeMapping {
        source: range,
        target: range,
    }]
}

extern "C" fn filter_for_sharing(_: Class, _: Sel) -> Id {
    counted::autorelease(METADATA_FILTERS.make(FilterState { sharing: true }))
}

extern "C" fn filter_by_metadata_filter(_: Class, _: Sel, items: Id, filter: Id) -> Id {
    let is_sharing = METADATA_FILTERS.value(filter).is_some_and(|state| state.sharing);
    if !is_sharing {
        return collections::array_autoreleased(&collections::array_items(items));
    }
    let kept: Vec<Id> = collections::array_items(items)
        .into_iter()
        .filter(|&item| {
            let identifier = item_identifier(item, 0);
            if identifier != 0 && SHARING_ALLOWED_IDENTIFIERS.contains(&string::get(identifier).as_str()) {
                return true;
            }
            let common = item_common_key(item, 0);
            common != 0 && SHARING_ALLOWED_COMMON_KEYS.contains(&string::get(common).as_str())
        })
        .collect();
    collections::array_autoreleased(&kept)
}

extern "C" fn filter_by_languages(_: Class, _: Sel, items: Id, languages: Id) -> Id {
    let preferred: Vec<String> = collections::array_items(languages)
        .into_iter()
        .map(|item| string::get(item).to_ascii_lowercase())
        .collect();
    let mut ranked: Vec<(usize, Id)> = Vec::new();
    for item in collections::array_items(items) {
        let tag = runtime::send(item, "extendedLanguageTag", &[]);
        if tag == 0 {
            continue;
        }
        let lower = string::get(tag).to_ascii_lowercase();
        let primary = lower.split('-').next().unwrap_or(&lower);
        if let Some(rank) = preferred.iter().position(|wanted| {
            let wanted_primary = wanted.split('-').next().unwrap_or(wanted);
            wanted == &lower || wanted_primary == primary
        }) {
            ranked.push((rank, item));
        }
    }
    ranked.sort_by_key(|&(rank, _)| rank);
    let ordered: Vec<Id> = ranked.into_iter().map(|(_, item)| item).collect();
    collections::array_autoreleased(&ordered)
}

extern "C" fn item_identifier(this: Id, _: Sel) -> Id {
    if let Some(stored) = property_get(this, "identifier") {
        if stored != 0 {
            return stored as Id;
        }
    }
    let space = property_get(this, "keySpace").unwrap_or(0) as Id;
    let key = property_get(this, "key").unwrap_or(0) as Id;
    if space != 0 && key != 0 {
        let joined = format!("{}/{}", string::get(space), string::get(key));
        return counted::autorelease(string::make(&joined));
    }
    0
}

extern "C" fn item_key_space(this: Id, _: Sel) -> Id {
    if let Some(stored) = property_get(this, "keySpace") {
        if stored != 0 {
            return stored as Id;
        }
    }
    let identifier = property_get(this, "identifier").unwrap_or(0) as Id;
    if identifier != 0 {
        if let Some((space, _)) = string::get(identifier).split_once('/') {
            return counted::autorelease(string::make(space));
        }
    }
    0
}

extern "C" fn item_key(this: Id, _: Sel) -> Id {
    if let Some(stored) = property_get(this, "key") {
        if stored != 0 {
            return stored as Id;
        }
    }
    let identifier = property_get(this, "identifier").unwrap_or(0) as Id;
    if identifier != 0 {
        if let Some((_, key)) = string::get(identifier).split_once('/') {
            return counted::autorelease(string::make(key));
        }
    }
    0
}

extern "C" fn item_common_key(this: Id, _: Sel) -> Id {
    if let Some(stored) = property_get(this, "commonKey") {
        if stored != 0 {
            return stored as Id;
        }
    }
    let space = item_key_space(this, 0);
    let key = item_key(this, 0);
    if space != 0 && key != 0 {
        if let Some(common) = common_key_for(&string::get(space), &string::get(key)) {
            return counted::autorelease(string::make(common));
        }
    }
    0
}

extern "C" fn asset_metadata(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&parsed_items_for_asset(this))
}

extern "C" fn asset_common_metadata(this: Id, _: Sel) -> Id {
    let common: Vec<Id> = parsed_items_for_asset(this)
        .into_iter()
        .filter(|&item| item_common_key(item, 0) != 0)
        .collect();
    collections::array_autoreleased(&common)
}

extern "C" fn asset_metadata_formats(this: Id, _: Sel) -> Id {
    let mut seen: Vec<&'static str> = Vec::new();
    for item in parsed_items_for_asset(this) {
        let space = item_key_space(item, 0);
        if space != 0 {
            let format = format_for_key_space(&string::get(space));
            if !seen.contains(&format) {
                seen.push(format);
            }
        }
    }
    let objects: Vec<Id> = seen.into_iter().map(string::make).collect();
    let array = collections::array_autoreleased(&objects);
    for object in objects {
        counted::release(object);
    }
    array
}

extern "C" fn asset_metadata_for_format(this: Id, _: Sel, format: Id) -> Id {
    let wanted = string::get(format);
    let matching: Vec<Id> = parsed_items_for_asset(this)
        .into_iter()
        .filter(|&item| {
            let space = item_key_space(item, 0);
            space != 0 && format_for_key_space(&string::get(space)) == wanted
        })
        .collect();
    collections::array_autoreleased(&matching)
}

extern "C" fn asset_creation_date(this: Id, _: Sel) -> Id {
    parsed_items_for_asset(this)
        .into_iter()
        .find(|&item| {
            let common = item_common_key(item, 0);
            common != 0 && string::get(common) == "creationDate"
        })
        .unwrap_or(0)
}

extern "C" fn asset_lyrics(this: Id, _: Sel) -> Id {
    parsed_items_for_asset(this)
        .into_iter()
        .find(|&item| {
            let common = item_common_key(item, 0);
            common != 0 && string::get(common) == "lyrics"
        })
        .map(|item| runtime::send(item, "stringValue", &[]))
        .unwrap_or(0)
}

extern "C" fn asset_track_groups(this: Id, _: Sel) -> Id {
    let Some(path) = asset_path(this) else {
        return collections::array_autoreleased(&[]);
    };
    let Some(moov) = read_moov_from_path(&path) else {
        return collections::array_autoreleased(&[]);
    };
    let (_, details) = parse_moov_details(&moov);
    let mut grouped: BTreeMap<i16, Vec<i32>> = BTreeMap::new();
    for detail in details {
        if detail.alternate_group != 0 {
            grouped.entry(detail.alternate_group).or_default().push(detail.track_id);
        }
    }
    let groups: Vec<Id> = grouped.into_values().map(make_track_group).collect();
    let array = collections::array_autoreleased(&groups);
    for group in groups {
        counted::release(group);
    }
    array
}

extern "C" fn asset_empty_array(_this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn asset_chapters_locale(_this: Id, _: Sel, _locale: Id, _keys: Id) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn asset_chapters_languages(_this: Id, _: Sel, _languages: Id) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn asset_preferred_rate(_this: Id, _: Sel) -> f32 {
    1.0
}

extern "C" fn asset_preferred_volume(_this: Id, _: Sel) -> f32 {
    1.0
}

extern "C" fn asset_preferred_transform(_this: Id, _: Sel) -> Transform {
    geometry::IDENTITY
}

extern "C" fn asset_invalid_time(_this: Id, _: Sel) -> CmTime {
    CmTime::INVALID
}

extern "C" fn asset_true(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn asset_false(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn asset_can_contain_fragments(this: Id, _: Sel) -> bool {
    asset_path(this)
        .as_deref()
        .and_then(scan_fragments_path)
        .is_some_and(|scan| scan.can_contain_fragments)
}

extern "C" fn asset_contains_fragments(this: Id, _: Sel) -> bool {
    asset_path(this)
        .as_deref()
        .and_then(scan_fragments_path)
        .is_some_and(|scan| scan.fragment_count > 0)
}

extern "C" fn asset_is_readable_flag(this: Id, _: Sel) -> bool {
    !asset_tracks(this).is_empty()
}

extern "C" fn track_segments(this: Id, _: Sel) -> Id {
    let items: Vec<Id> = track_mappings_for(this).into_iter().map(make_track_segment).collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn track_segment_for_time(this: Id, _: Sel, track_time: CmTime) -> Id {
    let mappings = track_mappings_for(this);
    let Some(index) = segment_index_for_time(&mappings, track_time) else {
        return 0;
    };
    counted::autorelease(make_track_segment(mappings[index]))
}

extern "C" fn track_sample_presentation_time(this: Id, _: Sel, track_time: CmTime) -> CmTime {
    map_track_time(&track_mappings_for(this), track_time)
}

extern "C" fn track_total_sample_bytes(this: Id, _: Sel) -> i64 {
    if let Some((_, detail)) = track_detail_for(this) {
        if detail.total_sample_bytes > 0 {
            return detail.total_sample_bytes;
        }
    }
    track_of(this)
        .and_then(|(asset, _)| asset_path(asset))
        .and_then(|path| std::fs::metadata(path).ok())
        .map_or(0, |metadata| metadata.len() as i64)
}

extern "C" fn track_characteristics(this: Id, _: Sel) -> Id {
    let Some((_, info)) = track_of(this) else {
        return collections::array_autoreleased(&[]);
    };
    let list: &[&str] = match info.media {
        "vide" => &["AVMediaCharacteristicVisual", "AVMediaCharacteristicFrameBased"],
        "soun" => &["AVMediaCharacteristicAudible"],
        "text" | "sbtl" | "clcp" => &["AVMediaCharacteristicLegible"],
        _ => &[],
    };
    let strings: Vec<Id> = list.iter().map(|name| string::make(name)).collect();
    let array = collections::array_autoreleased(&strings);
    for item in strings {
        counted::release(item);
    }
    array
}

extern "C" fn track_language_code(this: Id, _: Sel) -> Id {
    track_detail_for(this)
        .and_then(|(_, detail)| detail.language_code)
        .map_or(0, |code| counted::autorelease(string::make(&code)))
}

extern "C" fn track_extended_language_tag(this: Id, _: Sel) -> Id {
    track_detail_for(this)
        .and_then(|(_, detail)| detail.extended_language_tag.or(detail.language_code))
        .map_or(0, |tag| counted::autorelease(string::make(&tag)))
}

extern "C" fn track_preferred_volume(this: Id, _: Sel) -> f32 {
    if let Some((_, detail)) = track_detail_for(this) {
        return detail.preferred_volume;
    }
    track_of(this).map_or(0.0, |(_, info)| if info.media == "soun" { 1.0 } else { 0.0 })
}

extern "C" fn track_min_frame_duration(this: Id, _: Sel) -> CmTime {
    track_of(this).map_or(CmTime::INVALID, |(_, info)| least_frame_duration(&info))
}

extern "C" fn track_requires_reordering(this: Id, _: Sel) -> bool {
    track_detail_for(this).is_some_and(|(_, detail)| detail.has_composition_offsets)
}

extern "C" fn track_associated_tracks(_this: Id, _: Sel, _association: Id) -> Id {
    collections::array_autoreleased(&[])
}
