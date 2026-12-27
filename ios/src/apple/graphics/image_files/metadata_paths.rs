//! `CGImageMetadata` path resolution, mutation, enumeration, and XMP source/destination helpers.
//!
//! Used by `super::metadata::register` to expose all `CGImageMetadata*`, `CGImageSource*Metadata*`,
//! `CGImageDestination*Metadata*`, and `CGAnimateImage*` C entry points.
//!
//! Uses `super::{destination, metadata, source, xmp}`, `crate::apple::core_data::{collections, data,
//! string}`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach::BlockHeader`.
//!
//! Main parts, in order: `CGImageMetadata` queries and nested path lookup, tag/value mutation and
//! enumeration, XMP bridges, and image source/destination/animation helpers.

use std::sync::Mutex;

use super::destination::add_image_with_metadata;
use super::metadata::{
    build_tag, ensure_metadata_class, ensure_tag_class, metadata_create_empty, metadata_insert_namespace,
    metadata_insert_tag, read_metadata_snapshot, read_state, read_tag_info, tag_copy_value, MetadataState,
    MetadataTagState, TAG_TYPE_SEQ, TAG_TYPE_STRING, TAG_TYPE_STRUCTURE,
};
use super::source::{copy_upright_image_at_index, source_xmp_bytes};
use super::xmp::{parse_xmp_bytes, serialize_xmp_bytes, standard_namespace_for_prefix};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::BlockHeader;

pub(super) extern "C" fn metadata_get_type_id() -> usize {
    ensure_metadata_class().1
}

pub(super) extern "C" fn metadata_create_mutable() -> Id {
    metadata_create_empty()
}

pub(super) extern "C" fn metadata_create_mutable_copy(metadata: Id) -> Id {
    let copy = metadata_create_empty();
    if let Some((namespaces, tags)) = read_metadata_snapshot(metadata) {
        for (prefix, uri) in namespaces {
            metadata_insert_namespace(copy, &prefix, &uri);
        }
        for (path, tag) in tags {
            metadata_insert_tag(copy, &path, tag);
        }
    }
    copy
}

pub(super) extern "C" fn metadata_copy_tags(metadata: Id) -> Id {
    let Some(lock_state) = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0) else {
        return 0;
    };
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut keys: Vec<&String> = state.tags.keys().collect();
    keys.sort();
    let tags: Vec<Id> = keys
        .into_iter()
        .filter_map(|key| state.tags.get(key).copied())
        .collect();
    counted::retain(collections::array_from(&tags))
}

fn find_nested_tag(current: Id, path: &str) -> Id {
    if current == 0 || path.is_empty() {
        return current;
    }
    if let Some(rest) = path.strip_prefix("/?").or_else(|| path.strip_prefix('?')) {
        let (target_prefix, target_name) = rest.split_once(':').unwrap_or(("", rest));
        let Some((_, _, _, _, _, qualifiers)) = read_tag_info(current) else {
            return 0;
        };
        for qualifier in qualifiers {
            if let Some((_, qual_prefix, qual_name, ..)) = read_tag_info(qualifier) {
                if qual_name == target_name && (target_prefix.is_empty() || qual_prefix == target_prefix) {
                    return qualifier;
                }
            }
        }
        return 0;
    }
    if let Some(rest) = path.strip_prefix('[') {
        let Some((index_text, tail)) = rest.split_once(']') else {
            return 0;
        };
        let Ok(index) = index_text.parse::<usize>() else {
            return 0;
        };
        let Some((_, _, _, _, value, _)) = read_tag_info(current) else {
            return 0;
        };
        if value == 0 || !collections::is_array(value) {
            return 0;
        }
        let items = collections::array_items(value);
        let Some(&item) = items.get(index) else {
            return 0;
        };
        let next = tail.strip_prefix('.').unwrap_or(tail);
        return find_nested_tag(item, next);
    }
    let split_offset = path.find(['.', '[', '/']).unwrap_or(path.len());
    let segment = &path[..split_offset];
    let tail = &path[split_offset..];
    let field_name = segment.split_once(':').map_or(segment, |(_, local)| local);
    let Some((_, _, _, _, value, _)) = read_tag_info(current) else {
        return 0;
    };
    if value == 0 || !collections::is_dictionary(value) {
        return 0;
    }
    for (dict_key, dict_value) in collections::dictionary_pairs(value) {
        let key_text = string::get(dict_key);
        if key_text == segment || key_text == field_name {
            let next = tail.strip_prefix('.').unwrap_or(tail);
            return find_nested_tag(dict_value, next);
        }
    }
    0
}

pub(super) extern "C" fn metadata_copy_tag_with_path(metadata: Id, parent: Id, path: Id) -> Id {
    let path_text = string::get(path);
    if path_text.is_empty() {
        return 0;
    }
    if parent != 0 {
        let found = find_nested_tag(parent, &path_text);
        return if found != 0 { counted::retain(found) } else { 0 };
    }
    let Some(lock_state) = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0) else {
        return 0;
    };
    let state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&direct) = state.tags.get(&path_text) {
        return if direct != 0 { counted::retain(direct) } else { 0 };
    }
    let split_offset = path_text.find(['.', '[', '/']).unwrap_or(path_text.len());
    let root_key = &path_text[..split_offset];
    let tail = &path_text[split_offset..];
    let Some(&root_tag) = state.tags.get(root_key) else {
        return 0;
    };
    drop(state);
    let next = tail.strip_prefix('.').unwrap_or(tail);
    let found = find_nested_tag(root_tag, next);
    if found != 0 {
        counted::retain(found)
    } else {
        0
    }
}

pub(super) extern "C" fn metadata_copy_string_with_path(metadata: Id, parent: Id, path: Id) -> Id {
    let tag = metadata_copy_tag_with_path(metadata, parent, path);
    if tag == 0 {
        return 0;
    }
    if string::is_string(tag) {
        return tag;
    }
    let value = tag_copy_value(tag);
    counted::release(tag);
    if value == 0 {
        return 0;
    }
    if string::is_string(value) {
        value
    } else if runtime::responds(value, "description") {
        let text = string::get(runtime::send(value, "description", &[]));
        counted::release(value);
        string::make(&text)
    } else {
        counted::release(value);
        0
    }
}

pub(super) extern "C" fn metadata_register_namespace(metadata: Id, xmlns: Id, prefix: Id, _error_out: usize) -> bool {
    if metadata == 0 || xmlns == 0 || prefix == 0 {
        return false;
    }
    metadata_insert_namespace(metadata, &string::get(prefix), &string::get(xmlns));
    true
}

fn attach_qualifier(parent_tag: Id, qualifier_tag: Id) -> bool {
    let Some(lock_state) = read_state::<Mutex<MetadataTagState>>(parent_tag, ensure_tag_class().0) else {
        return false;
    };
    let Some((_, new_prefix, new_name, ..)) = read_tag_info(qualifier_tag) else {
        return false;
    };
    counted::keep(qualifier_tag);
    let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(found) = state.qualifiers.iter().position(|&existing| {
        read_tag_info(existing).is_some_and(|(_, existing_prefix, existing_name, ..)| {
            existing_prefix == new_prefix && existing_name == new_name
        })
    }) {
        let old = std::mem::replace(&mut state.qualifiers[found], qualifier_tag);
        counted::release(old);
    } else {
        state.qualifiers.push(qualifier_tag);
    }
    true
}

pub(super) extern "C" fn metadata_set_tag_with_path(metadata: Id, parent: Id, path: Id, tag: Id) -> bool {
    let path_text = string::get(path);
    if path_text.is_empty() || tag == 0 {
        return false;
    }
    if let Some((base_path, _qualifier_part)) = path_text.split_once("/?") {
        let host = if parent != 0 && base_path.is_empty() {
            counted::retain(parent)
        } else {
            metadata_copy_tag_with_path(metadata, parent, string::hand_out(base_path))
        };
        if host == 0 {
            return false;
        }
        let attached = attach_qualifier(host, tag);
        counted::release(host);
        return attached;
    }
    if parent != 0 {
        if let Some(lock_state) = read_state::<Mutex<MetadataTagState>>(parent, ensure_tag_class().0) {
            let mut state = lock_state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let mut pairs = if state.value != 0 && collections::is_dictionary(state.value) {
                collections::dictionary_pairs(state.value)
            } else {
                Vec::new()
            };
            let field = path_text.split_once(':').map_or(path_text.as_str(), |(_, local)| local);
            pairs.retain(|(entry_key, _)| string::get(*entry_key) != field);
            pairs.push((string::hand_out(field), tag));
            let dictionary = collections::dictionary_from(&pairs);
            counted::keep(dictionary);
            let old = std::mem::replace(&mut state.value, dictionary);
            if old != 0 {
                counted::release(old);
            }
            state.tag_type = TAG_TYPE_STRUCTURE;
            return true;
        }
        return false;
    }
    metadata_insert_tag(metadata, &path_text, tag);
    true
}

pub(super) extern "C" fn metadata_set_value_with_path(metadata: Id, parent: Id, path: Id, value: Id) -> bool {
    let key = string::get(path);
    let leaf = key.rsplit_once("/?").map_or(key.as_str(), |(_, qualifier)| qualifier);
    let (prefix, name) = leaf.split_once(':').unwrap_or(("", leaf));
    let namespace = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0)
        .and_then(|lock_state| {
            lock_state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .namespaces
                .get(prefix)
                .cloned()
        })
        .or_else(|| standard_namespace_for_prefix(prefix).map(String::from))
        .unwrap_or_else(|| String::from("http://ns.adobe.com/xap/1.0/"));
    let tag_type = if value != 0 && collections::is_array(value) {
        TAG_TYPE_SEQ
    } else if value != 0 && collections::is_dictionary(value) {
        TAG_TYPE_STRUCTURE
    } else {
        TAG_TYPE_STRING
    };
    let tag = build_tag(
        namespace,
        prefix.to_string(),
        name.to_string(),
        tag_type,
        value,
        Vec::new(),
    );
    let stored = metadata_set_tag_with_path(metadata, parent, path, tag);
    counted::release(tag);
    stored
}

pub(super) extern "C" fn metadata_remove_tag_with_path(metadata: Id, _parent: Id, path: Id) -> bool {
    let Some(lock_state) = read_state::<Mutex<MetadataState>>(metadata, ensure_metadata_class().0) else {
        return false;
    };
    let removed = lock_state
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .tags
        .remove(&string::get(path));
    if let Some(tag) = removed {
        if tag != 0 {
            counted::release(tag);
        }
        true
    } else {
        false
    }
}

pub(super) extern "C" fn metadata_enumerate_tags(metadata: Id, root_path: Id, _options: Id, block: usize) {
    if block == 0 {
        return;
    }
    let Some((_, mut entries)) = read_metadata_snapshot(metadata) else {
        return;
    };
    let filter_prefix = if root_path != 0 {
        string::get(root_path)
    } else {
        String::new()
    };
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let invoke: extern "C" fn(usize, Id, Id) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (path, tag) in entries {
        if !filter_prefix.is_empty() && !path.starts_with(&filter_prefix) {
            continue;
        }
        if !invoke(block, string::hand_out(&path), tag) {
            break;
        }
    }
}

pub(super) extern "C" fn metadata_copy_matching_property(metadata: Id, dictionary_name: Id, property_name: Id) -> Id {
    let key = format!("{}:{}", string::get(dictionary_name), string::get(property_name));
    metadata_copy_tag_with_path(metadata, 0, string::hand_out(&key))
}

pub(super) extern "C" fn metadata_set_matching_property(
    metadata: Id,
    dictionary_name: Id,
    property_name: Id,
    value: Id,
) -> bool {
    let key = format!("{}:{}", string::get(dictionary_name), string::get(property_name));
    metadata_set_value_with_path(metadata, 0, string::hand_out(&key), value)
}

pub(super) extern "C" fn metadata_create_xmp_data(metadata: Id, _options: Id) -> Id {
    let bytes = serialize_xmp_bytes(metadata);
    if bytes.is_empty() {
        return 0;
    }
    counted::retain(data::make(&bytes))
}

pub(super) extern "C" fn metadata_create_from_xmp_data(xmp_data: Id) -> Id {
    if xmp_data == 0 || !data::is_data(xmp_data) {
        return 0;
    }
    parse_xmp_bytes(&data::bytes(xmp_data))
}

// ----- Source, Destination, and Animation helpers -----

pub(super) extern "C" fn source_copy_metadata_at_index(source: Id, index: usize, _options: Id) -> Id {
    if source == 0 || index != 0 {
        return 0;
    }
    if let Some(xmp_bytes) = source_xmp_bytes(source) {
        let parsed = parse_xmp_bytes(&xmp_bytes);
        if parsed != 0 {
            return parsed;
        }
    }
    metadata_create_empty()
}

pub(super) extern "C" fn source_copy_auxiliary_data(_source: Id, _index: usize, _auxiliary_type: Id) -> Id {
    0
}

pub(super) extern "C" fn source_get_primary_index(_source: Id) -> usize {
    0
}

pub(super) extern "C" fn source_set_allowable_types(_allowable_types: Id) -> i32 {
    0
}

pub(super) extern "C" fn destination_add_image_and_metadata(destination: Id, image: Id, metadata: Id, options: Id) {
    add_image_with_metadata(destination, image, metadata, options);
}

pub(super) extern "C" fn destination_copy_image_source(
    destination: Id,
    source: Id,
    options: Id,
    _error_out: usize,
) -> bool {
    let image = copy_upright_image_at_index(source, 0);
    if image == 0 {
        return false;
    }
    let metadata = source_copy_metadata_at_index(source, 0, 0);
    add_image_with_metadata(destination, image, metadata, options);
    if metadata != 0 {
        counted::release(metadata);
    }
    counted::release(image);
    if let Some((address, _)) = crate::loader::symbols::lookup("_CGImageDestinationFinalize") {
        let finalize: extern "C" fn(Id) -> bool = unsafe { std::mem::transmute(address) };
        return finalize(destination);
    }
    false
}

pub(super) extern "C" fn destination_add_auxiliary_data(_destination: Id, _auxiliary_type: Id, _info: Id) {}

pub(super) extern "C" fn animate_image_at_url(url: Id, _options: Id, block: usize) -> i32 {
    if url == 0 || block == 0 {
        return -1;
    }
    let Some((create_addr, _)) = crate::loader::symbols::lookup("_CGImageSourceCreateWithURL") else {
        return -1;
    };
    let create: extern "C" fn(Id, Id) -> Id = unsafe { std::mem::transmute(create_addr) };
    let source = create(url, 0);
    run_single_frame_animation(source, block)
}

pub(super) extern "C" fn animate_image_data(image_data: Id, _options: Id, block: usize) -> i32 {
    if image_data == 0 || block == 0 {
        return -1;
    }
    let Some((create_addr, _)) = crate::loader::symbols::lookup("_CGImageSourceCreateWithData") else {
        return -1;
    };
    let create: extern "C" fn(Id, Id) -> Id = unsafe { std::mem::transmute(create_addr) };
    let source = create(image_data, 0);
    run_single_frame_animation(source, block)
}

fn run_single_frame_animation(source: Id, block: usize) -> i32 {
    if source == 0 {
        return -1;
    }
    let image = copy_upright_image_at_index(source, 0);
    counted::release(source);
    if image == 0 {
        return -1;
    }
    let invoke: extern "C" fn(usize, usize, Id, *mut bool) =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut stop = false;
    invoke(block, 0, image, &mut stop);
    counted::release(image);
    0
}
