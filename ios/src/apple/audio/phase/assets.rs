//! PHASE sound assets, sound-event node assets, global meta assets, and `PHASEAssetRegistry`.
//!
//! Used by `super::{event_tree, register, sound_events}` to load and decode sound assets from files or raw PCM
//! data and store registered PHASE assets by identifier.
//!
//! Uses `super::meta_and_groups::instantiate_meta_parameter`, `crate::apple::audio::engine::formats`,
//! `crate::apple::audio::sound::music_decode`, `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::shared::{counted, done_blocks, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `DecodedSoundAsset` and asset tables, `register`, lookup helpers, and
//! `PHASEAsset` / `PHASEAssetRegistry` Objective-C methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::meta_and_groups::instantiate_meta_parameter;
use crate::apple::audio::engine::formats::format_of;
use crate::apple::audio::sound::music_decode::{self, Source};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const ASSET_ERROR_DOMAIN: &str = "com.apple.coreaudio.phase";
/// `PHASEAssetErrorFailedToLoad`.
const FAILED_TO_LOAD: isize = 1_346_920_801;
/// `PHASEAssetErrorAlreadyExists`.
const ALREADY_EXISTS: isize = 1_346_920_804;
/// Two minutes of stereo sound, the most kept of one file.
const MOST_SAMPLES: usize = 48_000 * 2 * 120;

#[derive(Clone)]
pub(super) struct DecodedSoundAsset {
    pub(super) samples: Arc<Vec<f32>>,
    pub(super) sample_rate: f64,
}

/// Decoded sounds by the registry that holds them and their identifier.
static SOUND_ASSETS: Mutex<Option<HashMap<(Id, String), DecodedSoundAsset>>> = Mutex::new(None);
static REGISTRY_ASSETS: Mutex<Option<HashMap<Id, HashMap<String, Id>>>> = Mutex::new(None);

/// Registers `PHASEAsset`, `PHASESoundAsset`, `PHASESoundEventNodeAsset`, and `PHASEAssetRegistry`.
pub(super) fn register() {
    register_assets_and_registry();
}

/// The decoded stereo samples of a sound asset of `registry`.
pub(super) fn decoded_sound_asset(registry: Id, identifier: &str) -> Option<DecodedSoundAsset> {
    SOUND_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&(registry, identifier.to_string()))
        .cloned()
}

fn keep_sound(registry: Id, key: &str, samples: Vec<f32>, sample_rate: f64) {
    let asset = DecodedSoundAsset {
        samples: Arc::new(samples),
        sample_rate,
    };
    SOUND_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((registry, key.to_string()), asset);
}

/// Answers nil with an `NSError` that says why the asset was refused.
fn refused_code(error_out: *mut Id, code: isize, reason: &str) -> Id {
    if !error_out.is_null() {
        let failure = extras::error(ASSET_ERROR_DOMAIN, code, reason);
        unsafe { *error_out = counted::autorelease(failure) };
    }
    0
}

fn refused(error_out: *mut Id, reason: &str) -> Id {
    refused_code(error_out, FAILED_TO_LOAD, reason)
}

fn has_asset(registry: Id, key: &str) -> bool {
    REGISTRY_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&registry))
        .is_some_and(|map| map.contains_key(key))
}

/// Looks up any registered asset object inside `registry` by `identifier`.
pub(super) fn lookup_registry_asset(registry: Id, identifier: Id) -> Id {
    registry_asset_for_id(registry, 0, identifier)
}

/// Converts interleaved PCM samples of `channels` channels into interleaved stereo floats.
pub(super) fn to_stereo(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels == 2 {
        return samples.to_vec();
    }
    let step = channels.max(1);
    let mut stereo = Vec::with_capacity((samples.len() / step) * 2);
    for frame in samples.chunks_exact(step) {
        stereo.push(frame[0]);
        stereo.push(if step > 1 { frame[1] } else { frame[0] });
    }
    stereo
}

fn register_assets_and_registry() {
    let asset = define_class("PHASEAsset", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(asset, &[("identifier", asset_identifier as usize)]);

    let sound_asset = define_class("PHASESoundAsset", "PHASEAsset", OBJECT_INSTANCE_SIZE);
    methods(
        sound_asset,
        &[
            ("url", sound_asset_url as usize),
            ("data", sound_asset_data as usize),
            ("type", sound_asset_type as usize),
        ],
    );

    let _node_asset = define_class("PHASESoundEventNodeAsset", "PHASEAsset", OBJECT_INSTANCE_SIZE);
    let _global_meta_asset = define_class("PHASEGlobalMetaParameterAsset", "PHASEAsset", OBJECT_INSTANCE_SIZE);

    let registry = define_class("PHASEAssetRegistry", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        registry,
        &[
            (
                "registerGlobalMetaParameter:error:",
                registry_register_global_meta as usize,
            ),
            (
                "registerSoundEventAssetWithRootNode:identifier:error:",
                registry_register_sound_event_asset as usize,
            ),
            (
                "registerSoundAssetAtURL:identifier:assetType:channelLayout:normalizationMode:error:",
                registry_register_sound_url as usize,
            ),
            (
                "registerSoundAssetWithData:identifier:format:normalizationMode:error:",
                registry_register_sound_data as usize,
            ),
            (
                "unregisterAssetWithIdentifier:completion:",
                registry_unregister as usize,
            ),
            ("assetForIdentifier:", registry_asset_for_id as usize),
            ("globalMetaParameters", registry_global_metas as usize),
        ],
    );
}

fn clear_error(error_out: *mut Id) {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
}

fn store_registry_asset(registry: Id, key: String, asset: Id) {
    counted::keep(asset);
    let previous = REGISTRY_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(registry)
        .or_default()
        .insert(key, asset);
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn asset_identifier(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "identifier").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn sound_asset_url(this: Id, _: Sel) -> Id {
    property_get(this, "url").unwrap_or(0) as Id
}

extern "C" fn sound_asset_data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

extern "C" fn sound_asset_type(this: Id, _: Sel) -> isize {
    property_get(this, "type").unwrap_or(0) as isize
}

extern "C" fn registry_register_global_meta(this: Id, _: Sel, definition: Id, error_out: *mut Id) -> Id {
    clear_error(error_out);
    if definition == 0 {
        return 0;
    }
    let identifier = runtime::send(definition, "identifier", &[]);
    let key = string::get(identifier);
    if has_asset(this, &key) {
        return refused_code(
            error_out,
            ALREADY_EXISTS,
            "An asset with this identifier already exists.",
        );
    }
    let meta = instantiate_meta_parameter(definition);
    let asset = runtime::alloc_instance(runtime::class_named("PHASEGlobalMetaParameterAsset"));
    property_set_object(asset, "identifier", identifier);
    property_set_object(asset, "metaParameter", meta);
    counted::release(meta);
    store_registry_asset(this, key, asset);
    counted::autorelease(asset)
}

extern "C" fn registry_register_sound_event_asset(
    this: Id,
    _: Sel,
    root_node: Id,
    identifier: Id,
    error_out: *mut Id,
) -> Id {
    clear_error(error_out);
    let id_object = if identifier != 0 {
        identifier
    } else if root_node != 0 {
        runtime::send(root_node, "identifier", &[])
    } else {
        string::make("sound_event")
    };
    let key = string::get(id_object);
    if has_asset(this, &key) {
        return refused_code(
            error_out,
            ALREADY_EXISTS,
            "An asset with this identifier already exists.",
        );
    }
    let asset = runtime::alloc_instance(runtime::class_named("PHASESoundEventNodeAsset"));
    property_set_object(asset, "identifier", id_object);
    property_set_object(asset, "rootNode", root_node);
    store_registry_asset(this, key, asset);
    counted::autorelease(asset)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn registry_register_sound_url(
    this: Id,
    _: Sel,
    url: Id,
    identifier: Id,
    asset_type: isize,
    _channel_layout: Id,
    _normalization: isize,
    error_out: *mut Id,
) -> Id {
    clear_error(error_out);
    if url == 0 {
        return refused(error_out, "No file was given.");
    }
    let path = string::get(runtime::send(url, "path", &[]));
    let id_object = if identifier != 0 {
        identifier
    } else {
        string::make(&path)
    };
    let key = string::get(id_object);
    if has_asset(this, &key) {
        return refused_code(
            error_out,
            ALREADY_EXISTS,
            "An asset with this identifier already exists.",
        );
    }
    let Ok((mut opened, sample_rate)) = music_decode::open(&Source::File(path)) else {
        return refused(error_out, "The sound file could not be read.");
    };
    let mut decoded = Vec::new();
    while let Some(chunk) = music_decode::decode_packet(&mut opened) {
        decoded.extend_from_slice(&chunk);
        if decoded.len() > MOST_SAMPLES {
            break;
        }
    }
    if decoded.is_empty() {
        return refused(error_out, "The sound file holds no sound that can be decoded.");
    }
    keep_sound(this, &key, decoded, sample_rate);
    let asset = runtime::alloc_instance(runtime::class_named("PHASESoundAsset"));
    property_set_object(asset, "identifier", id_object);
    property_set_object(asset, "url", url);
    property_set(asset, "type", asset_type as u64);
    store_registry_asset(this, key, asset);
    counted::autorelease(asset)
}

#[allow(clippy::too_many_arguments)]
extern "C" fn registry_register_sound_data(
    this: Id,
    _: Sel,
    raw_data: Id,
    identifier: Id,
    format: Id,
    _normalization: isize,
    error_out: *mut Id,
) -> Id {
    clear_error(error_out);
    let id_object = if identifier != 0 {
        identifier
    } else {
        string::make("sound_data")
    };
    let key = string::get(id_object);
    if has_asset(this, &key) {
        return refused_code(
            error_out,
            ALREADY_EXISTS,
            "An asset with this identifier already exists.",
        );
    }
    let bytes = data::bytes(raw_data);
    let Some(asbd) = format_of(format) else {
        return refused(error_out, "The sound's format is missing.");
    };
    let samples = decode_raw_pcm(&bytes, asbd.bits, asbd.flags & 1 != 0);
    if samples.is_empty() {
        return refused(error_out, "The sound data is empty or in a format that cannot be read.");
    }
    let stereo = to_stereo(&samples, asbd.channels.max(1) as usize);
    keep_sound(this, &key, stereo, asbd.rate.max(1.0));
    let asset = runtime::alloc_instance(runtime::class_named("PHASESoundAsset"));
    property_set_object(asset, "identifier", id_object);
    property_set_object(asset, "data", raw_data);
    store_registry_asset(this, key, asset);
    counted::autorelease(asset)
}

fn decode_raw_pcm(bytes: &[u8], bits: u32, is_float: bool) -> Vec<f32> {
    if is_float && bits == 32 {
        bytes
            .chunks_exact(4)
            .map(|chunk| f32::from_ne_bytes(chunk.try_into().unwrap()))
            .collect()
    } else if bits == 16 {
        bytes
            .chunks_exact(2)
            .map(|chunk| f32::from(i16::from_ne_bytes(chunk.try_into().unwrap())) / 32768.0)
            .collect()
    } else {
        Vec::new()
    }
}

extern "C" fn registry_unregister(this: Id, _: Sel, identifier: Id, completion: usize) {
    let key = string::get(identifier);
    let removed = REGISTRY_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.get_mut(&this))
        .and_then(|map| map.remove(&key));
    if let Some(asset) = removed {
        counted::release(asset);
    }
    SOUND_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&(this, key)));
    done_blocks::tell_words(completion, [1, 0, 0], Vec::new());
}

extern "C" fn registry_asset_for_id(this: Id, _: Sel, identifier: Id) -> Id {
    let key = string::get(identifier);
    REGISTRY_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .and_then(|map| map.get(&key).copied())
        .unwrap_or(0)
}

extern "C" fn registry_global_metas(this: Id, _: Sel) -> Id {
    let global_class = runtime::class_named("PHASEGlobalMetaParameterAsset");
    let pairs: Vec<(Id, Id)> = REGISTRY_ASSETS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&this))
        .map(|map| {
            map.iter()
                .filter_map(|(key, &asset)| {
                    if runtime::send(asset, "isKindOfClass:", &[global_class]) != 0 {
                        let meta = property_get(asset, "metaParameter").unwrap_or(0) as Id;
                        if meta != 0 {
                            return Some((string::make(key), meta));
                        }
                    }
                    None
                })
                .collect()
        })
        .unwrap_or_default();
    collections::dictionary_from(&pairs)
}
