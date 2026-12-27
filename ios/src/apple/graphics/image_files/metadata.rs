//! ImageIO `CGImageMetadata`, `CGImageMetadataTag`, animation helpers, and HDR constants.
//!
//! Used by `super::register` and `super::{destination, xmp}`. Implements mutable XMP metadata
//! trees with namespaces, nested structure/array/qualifier path resolution, XMP XML parsing and
//! serialization, source/destination metadata bridging, `CGAnimateImage*WithBlock`, and constants.
//!
//! Uses `super::{destination, source, xmp}`, `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: tag types and state structs, `register`, sibling helpers for `xmp`,
//! `CGImageMetadataTag*`, `CGImageMetadata*` path operations, and source/destination helpers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::metadata_paths::{
    animate_image_at_url, animate_image_data, destination_add_auxiliary_data, destination_add_image_and_metadata,
    destination_copy_image_source, metadata_copy_matching_property, metadata_copy_string_with_path,
    metadata_copy_tag_with_path, metadata_copy_tags, metadata_create_from_xmp_data, metadata_create_mutable,
    metadata_create_mutable_copy, metadata_create_xmp_data, metadata_enumerate_tags, metadata_get_type_id,
    metadata_register_namespace, metadata_remove_tag_with_path, metadata_set_matching_property,
    metadata_set_tag_with_path, metadata_set_value_with_path, source_copy_auxiliary_data,
    source_copy_metadata_at_index, source_get_primary_index, source_set_allowable_types,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::define_class;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 16;
const PAYLOAD_OFFSET: usize = 8;

/// `CGImageMetadataType` values matching `<ImageIO/CGImageMetadata.h>`.
pub(super) const TAG_TYPE_STRING: i32 = 1;
pub(super) const TAG_TYPE_BAG: i32 = 2;
pub(super) const TAG_TYPE_SEQ: i32 = 3;
pub(super) const TAG_TYPE_ALT_ARRAY: i32 = 4;
pub(super) const TAG_TYPE_ALT_TEXT: i32 = 5;
pub(super) const TAG_TYPE_STRUCTURE: i32 = 6;

pub(super) struct MetadataTagState {
    pub(super) namespace: String,
    pub(super) prefix: String,
    pub(super) name: String,
    pub(super) tag_type: i32,
    pub(super) value: Id,
    pub(super) qualifiers: Vec<Id>,
}

impl Drop for MetadataTagState {
    fn drop(&mut self) {
        if self.value != 0 {
            counted::release(self.value);
        }
        for &qual in &self.qualifiers {
            if qual != 0 {
                counted::release(qual);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct MetadataState {
    pub(super) namespaces: HashMap<String, String>,
    pub(super) tags: HashMap<String, Id>,
}

impl Drop for MetadataState {
    fn drop(&mut self) {
        for &tag in self.tags.values() {
            if tag != 0 {
                counted::release(tag);
            }
        }
    }
}

static METADATA_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static TAG_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

pub(super) fn ensure_metadata_class() -> (Class, usize) {
    *METADATA_CLASS.get_or_init(|| {
        let class = define_class("CGImageMetadata", "NSObject", INSTANCE_SIZE);
        let type_id = type_ids::bind_counted_class(class);
        (class, type_id)
    })
}

pub(super) fn ensure_tag_class() -> (Class, usize) {
    *TAG_CLASS.get_or_init(|| {
        let class = define_class("CGImageMetadataTag", "NSObject", INSTANCE_SIZE);
        let type_id = type_ids::bind_counted_class(class);
        (class, type_id)
    })
}

fn make_state_object<T>(class: Class, value: T) -> Id {
    let instance = runtime::alloc_instance(class);
    let boxed = Box::into_raw(Box::new(value)) as usize;
    unsafe { *((instance + PAYLOAD_OFFSET) as *mut usize) = boxed };
    counted::track(instance, drop_boxed::<T>);
    instance
}

fn drop_boxed<T>(instance: Id) {
    let slot = (instance + PAYLOAD_OFFSET) as *mut *mut T;
    let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
    if !pointer.is_null() {
        unsafe { drop(Box::from_raw(pointer)) };
    }
}

pub(super) fn read_state<T>(instance: Id, expected_class: Class) -> Option<&'static T> {
    if instance == 0 || !counted::is_tracked(instance) || runtime::lock().class_of(instance) != expected_class {
        return None;
    }
    let pointer = unsafe { *((instance + PAYLOAD_OFFSET) as *const *const T) };
    if pointer.is_null() {
        None
    } else {
        Some(unsafe { &*pointer })
    }
}

const IMAGE_IO_CONSTANTS: &[(&str, &str)] = &[
    ("kCGComputeHDRStats", "kCGComputeHDRStats"),
    (
        "kCGImageDestinationEncodeAlternateColorSpace",
        "kCGImageDestinationEncodeAlternateColorSpace",
    ),
    (
        "kCGImageDestinationEncodeBaseColorSpace",
        "kCGImageDestinationEncodeBaseColorSpace",
    ),
    (
        "kCGImageDestinationEncodeBasePixelFormatRequest",
        "kCGImageDestinationEncodeBasePixelFormatRequest",
    ),
    (
        "kCGImageDestinationEncodeGainMapPixelFormatRequest",
        "kCGImageDestinationEncodeGainMapPixelFormatRequest",
    ),
    (
        "kCGImageDestinationEncodeGainMapSubsampleFactor",
        "kCGImageDestinationEncodeGainMapSubsampleFactor",
    ),
    (
        "kCGImageDestinationEncodeGenerateGainMapWithBaseImage",
        "kCGImageDestinationEncodeGenerateGainMapWithBaseImage",
    ),
    (
        "kCGImageDestinationEncodeIsBaseImage",
        "kCGImageDestinationEncodeIsBaseImage",
    ),
    ("kCGImagePropertyASTCBlockSize4x4", "4x4"),
    ("kCGImagePropertyASTCBlockSize8x8", "8x8"),
    (
        "kCGImageProviderPreferredTileHeight",
        "kCGImageProviderPreferredTileHeight",
    ),
    (
        "kCGImageProviderPreferredTileWidth",
        "kCGImageProviderPreferredTileWidth",
    ),
    ("kCGImageSourceAllowableTypes", "kCGImageSourceAllowableTypes"),
    ("kCGImageSourcePrioritizeQuality", "kCGImageSourcePrioritizeQuality"),
];

/// Registers all ImageIO metadata, auxiliary-data, animation, and HDR constant symbols.
pub(super) fn register(registry: &mut Registry) {
    ensure_metadata_class();
    ensure_tag_class();
    for (name, function) in [
        ("CGImageMetadataGetTypeID", metadata_get_type_id as usize),
        ("CGImageMetadataTagGetTypeID", tag_get_type_id as usize),
        ("CGImageMetadataCreateMutable", metadata_create_mutable as usize),
        (
            "CGImageMetadataCreateMutableCopy",
            metadata_create_mutable_copy as usize,
        ),
        ("CGImageMetadataTagCreate", tag_create as usize),
        ("CGImageMetadataTagCopyNamespace", tag_copy_namespace as usize),
        ("CGImageMetadataTagCopyPrefix", tag_copy_prefix as usize),
        ("CGImageMetadataTagCopyName", tag_copy_name as usize),
        ("CGImageMetadataTagCopyValue", tag_copy_value as usize),
        ("CGImageMetadataTagGetType", tag_get_type as usize),
        ("CGImageMetadataTagCopyQualifiers", tag_copy_qualifiers as usize),
        ("CGImageMetadataCopyTags", metadata_copy_tags as usize),
        ("CGImageMetadataCopyTagWithPath", metadata_copy_tag_with_path as usize),
        (
            "CGImageMetadataCopyStringValueWithPath",
            metadata_copy_string_with_path as usize,
        ),
        (
            "CGImageMetadataRegisterNamespaceForPrefix",
            metadata_register_namespace as usize,
        ),
        ("CGImageMetadataSetTagWithPath", metadata_set_tag_with_path as usize),
        ("CGImageMetadataSetValueWithPath", metadata_set_value_with_path as usize),
        (
            "CGImageMetadataRemoveTagWithPath",
            metadata_remove_tag_with_path as usize,
        ),
        (
            "CGImageMetadataEnumerateTagsUsingBlock",
            metadata_enumerate_tags as usize,
        ),
        (
            "CGImageMetadataCopyTagMatchingImageProperty",
            metadata_copy_matching_property as usize,
        ),
        (
            "CGImageMetadataSetValueMatchingImageProperty",
            metadata_set_matching_property as usize,
        ),
        ("CGImageMetadataCreateXMPData", metadata_create_xmp_data as usize),
        (
            "CGImageMetadataCreateFromXMPData",
            metadata_create_from_xmp_data as usize,
        ),
        (
            "CGImageSourceCopyMetadataAtIndex",
            source_copy_metadata_at_index as usize,
        ),
        (
            "CGImageSourceCopyAuxiliaryDataInfoAtIndex",
            source_copy_auxiliary_data as usize,
        ),
        ("CGImageSourceGetPrimaryImageIndex", source_get_primary_index as usize),
        ("CGImageSourceSetAllowableTypes", source_set_allowable_types as usize),
        (
            "CGImageDestinationAddImageAndMetadata",
            destination_add_image_and_metadata as usize,
        ),
        (
            "CGImageDestinationCopyImageSource",
            destination_copy_image_source as usize,
        ),
        (
            "CGImageDestinationAddAuxiliaryDataInfo",
            destination_add_auxiliary_data as usize,
        ),
        ("CGAnimateImageAtURLWithBlock", animate_image_at_url as usize),
        ("CGAnimateImageDataWithBlock", animate_image_data as usize),
    ] {
        registry.function(name, function);
    }

    for &(symbol_name, value) in IMAGE_IO_CONSTANTS {
        let cell: &'static Id = Box::leak(Box::new(string::make(value)));
        registry.data(symbol_name, cell as *const Id as usize);
    }
}

// ----- Sibling helpers shared with xmp.rs and destination.rs -----

/// Allocates an empty `+1` mutable `CGImageMetadata`.
pub(super) fn metadata_create_empty() -> Id {
    let (class, _) = ensure_metadata_class();
    make_state_object(class, Mutex::new(MetadataState::default()))
}

/// Allocates a `+1` `CGImageMetadataTag` retaining `value` and taking ownership of `qualifiers`.
pub(super) fn build_tag(
    namespace: String,
    prefix: String,
    name: String,
    tag_type: i32,
    value: Id,
    qualifiers: Vec<Id>,
) -> Id {
    counted::keep(value);
    let (class, _) = ensure_tag_class();
    make_state_object(
        class,
        Mutex::new(MetadataTagState {
            namespace,
            prefix,
            name,
            tag_type,
            value,
            qualifiers,
        }),
    )
}

/// Reads the fields of a `CGImageMetadataTag` for serialization or path traversal.
pub(super) fn read_tag_info(tag: Id) -> Option<(String, String, String, i32, Id, Vec<Id>)> {
    let lock_state = read_state::<Mutex<MetadataTagState>>(tag, ensure_tag_class().0)?;
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some((
        state.namespace.clone(),
        state.prefix.clone(),
        state.name.clone(),
        state.tag_type,
        state.value,
        state.qualifiers.clone(),
    ))
}

/// Inserts a namespace mapping into `metadata`.
pub(super) fn metadata_insert_namespace(metadata: Id, prefix: &str, uri: &str) {
    if let Some(lock_state) = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0) {
        lock_state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .namespaces
            .insert(prefix.to_string(), uri.to_string());
    }
}

/// Inserts a top-level tag into `metadata`, retaining `tag` and releasing any replaced tag.
pub(super) fn metadata_insert_tag(metadata: Id, path: &str, tag: Id) {
    let Some(lock_state) = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0) else {
        return;
    };
    counted::keep(tag);
    let old = lock_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tags
        .insert(path.to_string(), tag);
    if let Some(previous) = old {
        if previous != 0 {
            counted::release(previous);
        }
    }
}

/// Returns a cloned snapshot of `(namespaces, tags)` for `xmp::serialize_xmp_bytes`.
pub(super) fn read_metadata_snapshot(metadata: Id) -> Option<(HashMap<String, String>, Vec<(String, Id)>)> {
    let lock_state = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0)?;
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some((
        state.namespaces.clone(),
        state.tags.iter().map(|(k, &v)| (k.clone(), v)).collect(),
    ))
}

/// Copies XMP metadata embedded inside `source` at `index` (used by destination source copy).
pub(super) fn copy_source_metadata(source: Id, index: usize) -> Id {
    source_copy_metadata_at_index(source, index, 0)
}

// ----- CGImageMetadataTag -----

extern "C" fn tag_get_type_id() -> usize {
    ensure_tag_class().1
}

extern "C" fn tag_create(namespace: Id, prefix: Id, name: Id, tag_type: i32, value: Id) -> Id {
    if namespace == 0 || name == 0 {
        return 0;
    }
    build_tag(
        string::get(namespace),
        if prefix != 0 {
            string::get(prefix)
        } else {
            String::new()
        },
        string::get(name),
        tag_type,
        value,
        Vec::new(),
    )
}

extern "C" fn tag_copy_namespace(tag: Id) -> Id {
    read_tag_info(tag).map_or(0, |(namespace, ..)| string::make(&namespace))
}

extern "C" fn tag_copy_prefix(tag: Id) -> Id {
    read_tag_info(tag).map_or(0, |(_, prefix, ..)| string::make(&prefix))
}

extern "C" fn tag_copy_name(tag: Id) -> Id {
    read_tag_info(tag).map_or(0, |(_, _, name, ..)| string::make(&name))
}

pub(super) extern "C" fn tag_copy_value(tag: Id) -> Id {
    read_tag_info(tag).map_or(
        0,
        |(_, _, _, _, value, _)| {
            if value != 0 {
                counted::retain(value)
            } else {
                0
            }
        },
    )
}

extern "C" fn tag_get_type(tag: Id) -> i32 {
    read_tag_info(tag).map_or(-1, |(_, _, _, tag_type, ..)| tag_type)
}

extern "C" fn tag_copy_qualifiers(tag: Id) -> Id {
    let Some((_, _, _, _, _, qualifiers)) = read_tag_info(tag) else {
        return 0;
    };
    if qualifiers.is_empty() {
        return 0;
    }
    counted::retain(collections::array_from(&qualifiers))
}
