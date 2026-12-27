//! `AVMediaSelection`, `AVMutableMediaSelection`, and asset/player selection wiring.
//!
//! Used by `super::{later_answers, mod, variants}` and `AVPlayerItem` to build audio and subtitle
//! selection groups from MP4/MOV tracks or HLS `#EXT-X-MEDIA` renditions and track active choices.
//!
//! Uses `super::{media_selection_options, movie_header, tracks, variants}`,
//! `crate::apple::core_data::{collections, string}`, and `crate::apple::shared`.
//!
//! Main parts, in order: selection state table, `register`, building groups from MP4/MOV or HLS,
//! selection Objective-C handlers, and `AVAsset` / `AVPlayerItem` hooks.

use std::sync::Mutex;

use super::super::media::{asset_summary, remote_url_of_asset};
use super::media_selection_options::{
    self, group_allows_empty_of, group_characteristic, group_default_option_of, is_group, make_group, make_option,
    option_media_target, OptionState,
};
use super::movie_header::{parse_moov_details, read_moov_from_path};
use super::tracks::asset_path;
use super::variants::{allows_hls_playlist, parse_hls_media_renditions, read_bounded_playlist, HlsRendition};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) use super::media_selection_options::option_identity;

const CHARACTERISTIC_AUDIBLE: &str = "AVMediaCharacteristicAudible";
const CHARACTERISTIC_LEGIBLE: &str = "AVMediaCharacteristicLegible";
const OBJECT_SIZE_WITH_VALUE: usize = 16;

struct SelectionState {
    asset: Id,
    choices: Vec<(Id, Id)>,
}

impl Drop for SelectionState {
    fn drop(&mut self) {
        counted::release(self.asset);
        for (group, option) in self.choices.drain(..) {
            counted::release(group);
            counted::release(option);
        }
    }
}

static SELECTIONS: Kind<Mutex<SelectionState>> = Kind::new("AVMediaSelection");

/// Registers `AVMediaSelectionOption`, `AVMediaSelectionGroup`, `AVMediaSelection`,
/// `AVMutableMediaSelection`, and `AVAsset` / `AVPlayerItem` selection methods.
pub(super) fn register() {
    media_selection_options::register();

    SELECTIONS.define();
    let selection_class = SELECTIONS.class();
    methods(
        selection_class,
        &[
            ("asset", selection_asset as usize),
            (
                "selectedMediaOptionInMediaSelectionGroup:",
                selection_selected_option as usize,
            ),
            (
                "mediaSelectionCriteriaCanBeAppliedAutomaticallyToMediaSelectionGroup:",
                selection_can_apply_auto as usize,
            ),
            ("copyWithZone:", selection_copy as usize),
            ("mutableCopyWithZone:", selection_mutable_copy as usize),
        ],
    );

    let mutable_selection = define_class("AVMutableMediaSelection", "AVMediaSelection", OBJECT_SIZE_WITH_VALUE);
    methods(
        mutable_selection,
        &[(
            "selectMediaOption:inMediaSelectionGroup:",
            selection_select_option as usize,
        )],
    );

    let asset = runtime::class_named("AVAsset");
    methods(
        asset,
        &[
            (
                "availableMediaCharacteristicsWithMediaSelectionOptions",
                asset_available_characteristics as usize,
            ),
            (
                "mediaSelectionGroupForMediaCharacteristic:",
                asset_selection_group as usize,
            ),
            ("preferredMediaSelection", asset_preferred_selection as usize),
            ("allMediaSelections", asset_all_selections as usize),
        ],
    );

    let item = runtime::class_named("AVPlayerItem");
    methods(
        item,
        &[
            ("currentMediaSelection", item_current_selection as usize),
            ("selectMediaOption:inMediaSelectionGroup:", item_select_option as usize),
            (
                "selectMediaOptionAutomaticallyInMediaSelectionGroup:",
                item_select_auto as usize,
            ),
            (
                "selectedMediaOptionInMediaSelectionGroup:",
                item_selected_option as usize,
            ),
        ],
    );
}

/// Builds or fetches the cached media selection groups for `asset`.
pub(super) fn groups_for_asset(asset: Id) -> Vec<(String, Id)> {
    if asset == 0 {
        return Vec::new();
    }
    if let Some(cached) = property_get(asset, "mediaSelectionGroups") {
        let list = collections::array_items(cached as Id);
        return list
            .into_iter()
            .filter_map(|group| Some((group_characteristic(group)?, group)))
            .collect();
    }
    let built = build_groups_for_asset(asset);
    let raw_ids: Vec<Id> = built.iter().map(|(_, group)| *group).collect();
    let array = collections::array_from(&raw_ids);
    property_set_object(asset, "mediaSelectionGroups", array);
    counted::release(array);
    for (_, group) in &built {
        counted::release(*group);
    }
    if let Some(cached) = property_get(asset, "mediaSelectionGroups") {
        collections::array_items(cached as Id)
            .into_iter()
            .filter_map(|group| Some((group_characteristic(group)?, group)))
            .collect()
    } else {
        Vec::new()
    }
}

fn asset_has_playlist_extension(asset: Id, path: &str) -> bool {
    let lower_path = path.to_ascii_lowercase();
    if lower_path.ends_with(".m3u8") || lower_path.ends_with(".m3u") {
        return true;
    }
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    if url == 0 {
        return false;
    }
    let url_path = string::get(runtime::send(url, "path", &[])).to_ascii_lowercase();
    url_path.ends_with(".m3u8") || url_path.ends_with(".m3u")
}

fn build_groups_for_asset(asset: Id) -> Vec<(String, Id)> {
    // A remote playlist names its renditions; a remote file has no groups until it is here.
    if remote_url_of_asset(asset).is_some() {
        let summary = asset_summary(asset);
        return match summary.as_ref().and_then(|summary| summary.playlist.as_ref()) {
            Some((_, text)) => build_hls_groups(&parse_hls_media_renditions(text)),
            None => Vec::new(),
        };
    }
    let Some(path) = asset_path(asset) else {
        return Vec::new();
    };
    if asset_has_playlist_extension(asset, &path) {
        if !allows_hls_playlist(asset) {
            return Vec::new();
        }
        if let Some(text) = read_bounded_playlist(&path) {
            return build_hls_groups(&parse_hls_media_renditions(&text));
        }
        return Vec::new();
    }
    let Some(moov) = read_moov_from_path(&path) else {
        return Vec::new();
    };
    let (_, details) = parse_moov_details(&moov);
    let mut audio_options = Vec::new();
    let mut legible_options = Vec::new();
    for detail in details {
        let language = detail.language_tag();
        let display_name = detail
            .display_name
            .or_else(|| language.clone())
            .unwrap_or_else(|| format!("Track {}", detail.track_id));
        let subtypes = if detail.codec != 0 {
            vec![detail.codec]
        } else {
            Vec::new()
        };
        match detail.media_type {
            "soun" => {
                audio_options.push(make_option(OptionState {
                    media_type: "soun".to_string(),
                    subtypes,
                    characteristics: vec![CHARACTERISTIC_AUDIBLE.to_string()],
                    language_tag: language,
                    display_name,
                    playable: true,
                    group_id: "audio".to_string(),
                    track_id: detail.track_id,
                    uri: None,
                }));
            }
            "sbtl" | "text" | "clcp" => {
                legible_options.push(make_option(OptionState {
                    media_type: detail.media_type.to_string(),
                    subtypes,
                    characteristics: vec![CHARACTERISTIC_LEGIBLE.to_string()],
                    language_tag: language,
                    display_name,
                    playable: true,
                    group_id: "subtitles".to_string(),
                    track_id: detail.track_id,
                    uri: None,
                }));
            }
            _ => {}
        }
    }
    let mut groups = Vec::new();
    if !audio_options.is_empty() {
        let default_option = counted::retain(audio_options[0]);
        let group = make_group(CHARACTERISTIC_AUDIBLE, audio_options, default_option, false);
        groups.push((CHARACTERISTIC_AUDIBLE.to_string(), group));
    }
    if !legible_options.is_empty() {
        let default_option = counted::retain(legible_options[0]);
        let group = make_group(CHARACTERISTIC_LEGIBLE, legible_options, default_option, true);
        groups.push((CHARACTERISTIC_LEGIBLE.to_string(), group));
    }
    groups
}

fn build_hls_groups(renditions: &[HlsRendition]) -> Vec<(String, Id)> {
    let mut audio_options = Vec::new();
    let mut audio_default = 0;
    let mut subtitle_options = Vec::new();
    let mut subtitle_default = 0;
    for rendition in renditions {
        match rendition.kind.as_str() {
            "AUDIO" => {
                let option = make_option(OptionState {
                    media_type: "soun".to_string(),
                    subtypes: Vec::new(),
                    characteristics: vec![CHARACTERISTIC_AUDIBLE.to_string()],
                    language_tag: rendition.language.clone(),
                    display_name: rendition.name.clone(),
                    playable: true,
                    group_id: rendition.group_id.clone(),
                    track_id: 0,
                    uri: rendition.uri.clone(),
                });
                if rendition.is_default && audio_default == 0 {
                    audio_default = counted::retain(option);
                }
                audio_options.push(option);
            }
            "SUBTITLES" | "CLOSED-CAPTIONS" => {
                let option = make_option(OptionState {
                    media_type: "sbtl".to_string(),
                    subtypes: Vec::new(),
                    characteristics: vec![CHARACTERISTIC_LEGIBLE.to_string()],
                    language_tag: rendition.language.clone(),
                    display_name: rendition.name.clone(),
                    playable: true,
                    group_id: rendition.group_id.clone(),
                    track_id: 0,
                    uri: rendition.uri.clone(),
                });
                if rendition.is_default && subtitle_default == 0 {
                    subtitle_default = counted::retain(option);
                }
                subtitle_options.push(option);
            }
            _ => {}
        }
    }
    let mut groups = Vec::new();
    if !audio_options.is_empty() {
        if audio_default == 0 {
            audio_default = counted::retain(audio_options[0]);
        }
        groups.push((
            CHARACTERISTIC_AUDIBLE.to_string(),
            make_group(CHARACTERISTIC_AUDIBLE, audio_options, audio_default, false),
        ));
    }
    if !subtitle_options.is_empty() {
        groups.push((
            CHARACTERISTIC_LEGIBLE.to_string(),
            make_group(CHARACTERISTIC_LEGIBLE, subtitle_options, subtitle_default, true),
        ));
    }
    groups
}

fn make_selection(asset: Id, choices: Vec<(Id, Id)>, mutable: bool) -> Id {
    let class_name = if mutable {
        "AVMutableMediaSelection"
    } else {
        "AVMediaSelection"
    };
    let retained_choices = choices
        .into_iter()
        .map(|(group, option)| (counted::retain(group), counted::retain(option)))
        .collect();
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    SELECTIONS.adopt(
        instance,
        Mutex::new(SelectionState {
            asset: counted::retain(asset),
            choices: retained_choices,
        }),
    )
}

extern "C" fn selection_asset(this: Id, _: Sel) -> Id {
    SELECTIONS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).asset
    })
}

extern "C" fn selection_selected_option(this: Id, _: Sel, group: Id) -> Id {
    if group == 0 {
        return 0;
    }
    let Some(lock) = SELECTIONS.value(this) else {
        return 0;
    };
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .choices
        .iter()
        .find(|&&(stored_group, _)| stored_group == group)
        .map(|&(_, option)| option)
        .unwrap_or(0)
}

extern "C" fn selection_can_apply_auto(_this: Id, _: Sel, group: Id) -> bool {
    is_group(group)
}

extern "C" fn selection_select_option(this: Id, _: Sel, option: Id, group: Id) {
    if group == 0 {
        return;
    }
    let Some(lock) = SELECTIONS.value(this) else {
        return;
    };
    let mut removed = Vec::new();
    {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.choices.retain(|&(stored_group, stored_option)| {
            if stored_group == group {
                removed.push((stored_group, stored_option));
                false
            } else {
                true
            }
        });
        if option != 0 {
            state.choices.push((counted::retain(group), counted::retain(option)));
        }
    }
    for (old_group, old_option) in removed {
        counted::release(old_group);
        counted::release(old_option);
    }
}

extern "C" fn selection_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let Some(lock) = SELECTIONS.value(this) else {
        return 0;
    };
    let (asset, choices) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.asset, state.choices.clone())
    };
    make_selection(asset, choices, false)
}

extern "C" fn selection_mutable_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let Some(lock) = SELECTIONS.value(this) else {
        return 0;
    };
    let (asset, choices) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.asset, state.choices.clone())
    };
    make_selection(asset, choices, true)
}

extern "C" fn asset_available_characteristics(this: Id, _: Sel) -> Id {
    let names: Vec<Id> = groups_for_asset(this)
        .into_iter()
        .map(|(name, _)| string::make(&name))
        .collect();
    let array = collections::array_autoreleased(&names);
    for name in names {
        counted::release(name);
    }
    array
}

extern "C" fn asset_selection_group(this: Id, _: Sel, characteristic: Id) -> Id {
    let wanted = string::get(characteristic);
    groups_for_asset(this)
        .into_iter()
        .find(|(name, _)| name == &wanted)
        .map(|(_, group)| group)
        .unwrap_or(0)
}

extern "C" fn asset_preferred_selection(this: Id, _: Sel) -> Id {
    let choices: Vec<(Id, Id)> = groups_for_asset(this)
        .into_iter()
        .filter_map(|(_, group)| {
            let default_option = group_default_option_of(group);
            (default_option != 0).then_some((group, default_option))
        })
        .collect();
    counted::autorelease(make_selection(this, choices, false))
}

extern "C" fn asset_all_selections(this: Id, _: Sel) -> Id {
    let preferred = asset_preferred_selection(this, 0);
    collections::array_autoreleased(&[preferred])
}

fn ensure_item_selection(item: Id) -> Id {
    if let Some(existing) = property_get(item, "currentMediaSelection") {
        if existing != 0 {
            return existing as Id;
        }
    }
    let asset = property_get(item, "asset").unwrap_or(0) as Id;
    let choices: Vec<(Id, Id)> = groups_for_asset(asset)
        .into_iter()
        .filter_map(|(_, group)| {
            let default_option = group_default_option_of(group);
            (default_option != 0).then_some((group, default_option))
        })
        .collect();
    let selection = make_selection(asset, choices, true);
    property_set_object(item, "currentMediaSelection", selection);
    counted::release(selection);
    property_get(item, "currentMediaSelection").unwrap_or(0) as Id
}

extern "C" fn item_current_selection(this: Id, _: Sel) -> Id {
    let selection = ensure_item_selection(this);
    counted::autorelease(selection_copy(selection, 0, 0))
}

extern "C" fn item_select_option(this: Id, _: Sel, option: Id, group: Id) {
    if option == 0 && !group_allows_empty_of(group) {
        return;
    }
    let selection = ensure_item_selection(this);
    selection_select_option(selection, 0, option, group);
    let Some(characteristic) = group_characteristic(group) else {
        return;
    };
    if characteristic == CHARACTERISTIC_LEGIBLE {
        if option == 0 {
            crate::apple::media::media::legible_selection_changed(this, None, None, true);
        } else {
            let (track_id, uri) = option_media_target(option).unwrap_or((0, None));
            crate::apple::media::media::legible_selection_changed(this, (track_id > 0).then_some(track_id), uri, false);
        }
    } else if characteristic == CHARACTERISTIC_AUDIBLE {
        let (track_id, uri) = if option == 0 {
            (0, None)
        } else {
            option_media_target(option).unwrap_or((0, None))
        };
        crate::apple::media::media::audible_selection_changed(this, track_id, uri, option == 0);
        crate::apple::media::media::refresh_screen_volume_for_item(this);
    }
}

extern "C" fn item_select_auto(this: Id, _: Sel, group: Id) {
    let default_option = group_default_option_of(group);
    item_select_option(this, 0, default_option, group);
}

extern "C" fn item_selected_option(this: Id, _: Sel, group: Id) -> Id {
    let selection = ensure_item_selection(this);
    selection_selected_option(selection, 0, group)
}
