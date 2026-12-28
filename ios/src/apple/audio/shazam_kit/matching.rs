//! ShazamKit custom catalog persistence, session matching, and `UTType` extensions.
//!
//! Used by `super::register`. Uses `super::{append_mono_samples, call_nsobject_dealloc,
//! generator_signature, is_valid_signature, item_lookup, read_pcm_mono, signature_match,
//! write_shazam_error}`, `core_data::{collections, data, plist, string}`, `services::extras`,
//! `shared::{counted, done_blocks, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `CatalogEntry` storage, `wire_custom_catalog`, `wire_session_and_uttype`,
//! `SHCustomCatalog` persistence handlers, and `SHSession` / `UTType` handlers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::{
    append_mono_samples, call_nsobject_dealloc, generator_signature, is_valid_signature, item_lookup, read_pcm_mono,
    signature_match, write_shazam_error, ERROR_CATALOG_INVALID, ERROR_MATCH_FAILED, ERROR_SIGNATURE_INVALID,
    SHAZAM_ERROR_DOMAIN,
};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MAX_CATALOG_BYTES: usize = 16 * 1024 * 1024;
const MAX_CATALOG_ENTRIES: usize = 10_000;

#[derive(Clone)]
struct CatalogEntry {
    signature_bytes: Vec<u8>,
    media_items: Vec<Id>,
}

fn catalog_store() -> &'static Mutex<HashMap<Id, Vec<CatalogEntry>>> {
    static STORE: OnceLock<Mutex<HashMap<Id, Vec<CatalogEntry>>>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn wire_custom_catalog() {
    let catalog = runtime::class_named("SHCustomCatalog");
    class_methods(catalog, &[("new", custom_catalog_new as usize)]);
    methods(
        catalog,
        &[
            ("init", custom_catalog_init as usize),
            ("initWithDataRepresentation:error:", custom_catalog_init_data as usize),
            ("dataRepresentation", custom_catalog_data as usize),
            (
                "addReferenceSignature:representingMediaItems:error:",
                custom_catalog_add_reference as usize,
            ),
            ("addCustomCatalogFromURL:error:", custom_catalog_add_url as usize),
            ("writeToURL:error:", custom_catalog_write_url as usize),
            ("dealloc", custom_catalog_dealloc as usize),
        ],
    );
}

pub(super) fn wire_session_and_uttype() {
    let session = runtime::class_named("SHSession");
    methods(
        session,
        &[
            ("init", session_init as usize),
            ("initWithCatalog:", session_init_catalog as usize),
            ("matchSignature:", session_match_signature as usize),
            ("matchStreamingBuffer:atTime:", session_match_buffer as usize),
            // For the Swift layer's `results`, which must not take the program's delegate's place.
            ("gamebridgeSetWatcher:", session_set_watcher as usize),
        ],
    );
    let uttype = runtime::class_named("UTType");
    if uttype != 0 {
        class_methods(
            uttype,
            &[
                ("SHSignatureContentType", uttype_signature as usize),
                ("SHCustomCatalogContentType", uttype_custom_catalog as usize),
            ],
        );
    }
}

// ----- SHCustomCatalog & SHSession -----

extern "C" fn custom_catalog_new(class: Class, _: Sel) -> Id {
    custom_catalog_init(runtime::alloc_instance(class), 0)
}

extern "C" fn custom_catalog_init(this: Id, _: Sel) -> Id {
    catalog_store().lock().unwrap().entry(this).or_default();
    this
}

fn release_entries(entries: Vec<CatalogEntry>) {
    for entry in entries {
        for item in entry.media_items {
            if item != 0 {
                counted::release(item);
            }
        }
    }
}

extern "C" fn custom_catalog_dealloc(this: Id, _: Sel) {
    let removed = catalog_store().lock().unwrap().remove(&this);
    if let Some(entries) = removed {
        release_entries(entries);
    }
    call_nsobject_dealloc(this);
}

extern "C" fn custom_catalog_add_reference(
    this: Id,
    _: Sel,
    signature: Id,
    media_items: Id,
    error_out: *mut Id,
) -> bool {
    let raw = if signature != 0 {
        property_get(signature, "dataRepresentation").unwrap_or(0) as Id
    } else {
        0
    };
    let bytes = data::bytes(raw);
    if !is_valid_signature(&bytes) {
        write_shazam_error(error_out, ERROR_SIGNATURE_INVALID, "Reference signature is invalid");
        return false;
    }
    let items: Vec<Id> = collections::array_items(media_items)
        .into_iter()
        .map(counted::retain)
        .collect();
    catalog_store()
        .lock()
        .unwrap()
        .entry(this)
        .or_default()
        .push(CatalogEntry {
            signature_bytes: bytes,
            media_items: items,
        });
    true
}

extern "C" fn custom_catalog_data(this: Id, _: Sel) -> Id {
    let entries = catalog_store().lock().unwrap().get(&this).cloned().unwrap_or_default();
    let encoded: Vec<Value> = entries
        .iter()
        .map(|entry| {
            let titles: Vec<Value> = entry
                .media_items
                .iter()
                .map(|&item| {
                    let title = item_lookup(item, "sh_title");
                    Value::String(if title != 0 { string::get(title) } else { String::new() })
                })
                .collect();
            Value::Dict(vec![
                ("signature".to_string(), Value::Data(entry.signature_bytes.clone())),
                ("titles".to_string(), Value::Array(titles)),
            ])
        })
        .collect();
    let bytes = plist::to_binary(&Value::Array(encoded));
    counted::autorelease(data::make(&bytes))
}

fn parse_catalog_entries(bytes: &[u8]) -> Result<Vec<CatalogEntry>, String> {
    if bytes.is_empty() || bytes.len() > MAX_CATALOG_BYTES {
        return Err("Custom catalog data is empty or exceeds size limit".to_string());
    }
    let Some(Value::Array(entries)) = plist::parse(bytes) else {
        return Err("Invalid custom catalog data".to_string());
    };
    if entries.len() > MAX_CATALOG_ENTRIES {
        return Err("Custom catalog exceeds entry limit".to_string());
    }
    let mut loaded = Vec::with_capacity(entries.len());
    for entry in entries {
        let Value::Dict(fields) = entry else {
            release_entries(loaded);
            return Err("Custom catalog entry must be a dictionary".to_string());
        };
        let mut signature_bytes = Vec::new();
        let mut items = Vec::new();
        for (name, field) in fields {
            match (name.as_str(), field) {
                ("signature", Value::Data(raw_sig)) => signature_bytes = raw_sig,
                ("titles", Value::Array(titles)) => {
                    for title in titles {
                        if let Value::String(text) = title {
                            let key = string::make("sh_title");
                            let val = string::make(&text);
                            let dict = collections::dictionary_from(&[(key, val)]);
                            counted::release(key);
                            counted::release(val);
                            let item = runtime::alloc_instance(runtime::class_named("SHMediaItem"));
                            property_set_object(item, "properties", dict);
                            counted::release(dict);
                            items.push(item);
                        }
                    }
                }
                _ => {}
            }
        }
        if !is_valid_signature(&signature_bytes) {
            release_entries(loaded);
            for item in items {
                counted::release(item);
            }
            return Err("Custom catalog contains an invalid signature".to_string());
        }
        loaded.push(CatalogEntry {
            signature_bytes,
            media_items: items,
        });
    }
    Ok(loaded)
}

extern "C" fn custom_catalog_init_data(this: Id, _: Sel, raw: Id, error_out: *mut Id) -> Id {
    let bytes = data::bytes(raw);
    match parse_catalog_entries(&bytes) {
        Ok(loaded) => {
            let old = catalog_store().lock().unwrap().insert(this, loaded);
            if let Some(previous) = old {
                release_entries(previous);
            }
            this
        }
        Err(message) => {
            write_shazam_error(error_out, ERROR_CATALOG_INVALID, &message);
            counted::release(this);
            0
        }
    }
}

extern "C" fn custom_catalog_add_url(this: Id, _: Sel, url: Id, error_out: *mut Id) -> bool {
    let path = if url != 0 {
        string::get(runtime::send(url, "path", &[]))
    } else {
        String::new()
    };
    let Ok(metadata) = std::fs::metadata(&path) else {
        write_shazam_error(error_out, ERROR_CATALOG_INVALID, "Could not stat custom catalog file");
        return false;
    };
    if metadata.len() as usize > MAX_CATALOG_BYTES {
        write_shazam_error(
            error_out,
            ERROR_CATALOG_INVALID,
            "Custom catalog file exceeds size limit",
        );
        return false;
    }
    let Ok(bytes) = std::fs::read(&path) else {
        write_shazam_error(error_out, ERROR_CATALOG_INVALID, "Could not read custom catalog file");
        return false;
    };
    match parse_catalog_entries(&bytes) {
        Ok(loaded) => {
            catalog_store().lock().unwrap().entry(this).or_default().extend(loaded);
            true
        }
        Err(message) => {
            write_shazam_error(error_out, ERROR_CATALOG_INVALID, &message);
            false
        }
    }
}

extern "C" fn custom_catalog_write_url(this: Id, _: Sel, url: Id, error_out: *mut Id) -> bool {
    let path = if url != 0 {
        string::get(runtime::send(url, "path", &[]))
    } else {
        String::new()
    };
    let raw = custom_catalog_data(this, 0);
    let bytes = data::bytes(raw);
    if let Err(problem) = std::fs::write(&path, bytes) {
        write_shazam_error(error_out, ERROR_CATALOG_INVALID, &problem.to_string());
        return false;
    }
    true
}

extern "C" fn session_init(this: Id, _: Sel) -> Id {
    let catalog = counted::autorelease(runtime::alloc_instance(runtime::class_named("SHCatalog")));
    property_set_object(this, "catalog", catalog);
    this
}

extern "C" fn session_init_catalog(this: Id, _: Sel, catalog: Id) -> Id {
    property_set_object(this, "catalog", catalog);
    this
}

extern "C" fn session_set_watcher(this: Id, _: Sel, watcher: Id) {
    property_set_object(this, "watcher", watcher);
}

/// Those of the program's delegate and the Swift layer's watcher that answer to `selector`.
fn listeners(session: Id, selector: &'static str) -> impl Iterator<Item = Id> {
    ["delegate", "watcher"]
        .into_iter()
        .map(move |key| property_get(session, key).unwrap_or(0) as Id)
        .filter(move |&listener| listener != 0 && runtime::responds(listener, selector))
}

fn match_signature_against_session(session: Id, signature: Id) {
    let catalog = property_get(session, "catalog").unwrap_or(0) as Id;
    let query_data = if signature != 0 {
        property_get(signature, "dataRepresentation").unwrap_or(0) as Id
    } else {
        0
    };
    let query_bytes = data::bytes(query_data);
    let entries = catalog_store()
        .lock()
        .unwrap()
        .get(&catalog)
        .cloned()
        .unwrap_or_default();
    let mut best: Option<(f64, f64, Vec<Id>)> = None;
    for entry in entries {
        if let Some((score, offset)) = signature_match(&query_bytes, &entry.signature_bytes) {
            if best.as_ref().is_none_or(|(current, _, _)| score > *current) {
                best = Some((score, offset, entry.media_items));
            }
        }
    }
    if let Some((score, offset, items)) = best {
        let matched: Vec<Id> = items
            .into_iter()
            .map(|item| {
                let copy = counted::autorelease(runtime::alloc_instance(runtime::class_named("SHMatchedMediaItem")));
                let props = property_get(item, "properties").unwrap_or(0) as Id;
                property_set_object(copy, "properties", props);
                property_set(copy, "confidence", score.to_bits());
                property_set(copy, "matchOffset", offset.to_bits());
                copy
            })
            .collect();
        let match_object = counted::autorelease(runtime::alloc_instance(runtime::class_named("SHMatch")));
        property_set_object(
            match_object,
            "mediaItems",
            counted::autorelease(collections::array_from(&matched)),
        );
        property_set_object(match_object, "querySignature", signature);
        for listener in listeners(session, "session:didFindMatch:") {
            runtime::send(listener, "session:didFindMatch:", &[session, match_object]);
        }
    } else {
        let error = counted::autorelease(extras::error(
            SHAZAM_ERROR_DOMAIN,
            ERROR_MATCH_FAILED,
            "No matching signature found",
        ));
        for listener in listeners(session, "session:didNotFindMatchForSignature:error:") {
            runtime::send(
                listener,
                "session:didNotFindMatchForSignature:error:",
                &[session, signature, error],
            );
        }
    }
}

extern "C" fn session_match_signature(this: Id, _: Sel, signature: Id) {
    let kept_session = counted::retain(this);
    let kept_signature = if signature != 0 { counted::retain(signature) } else { 0 };
    done_blocks::run(0, move || {
        match_signature_against_session(kept_session, kept_signature);
        if kept_signature != 0 {
            counted::release(kept_signature);
        }
        counted::release(kept_session);
    });
}

extern "C" fn session_match_buffer(this: Id, _: Sel, buffer: Id, _time: Id) {
    let Some((mono, sample_rate)) = read_pcm_mono(buffer) else {
        return;
    };
    if mono.is_empty() {
        return;
    }
    let mut generator = property_get(this, "streamGenerator").unwrap_or(0) as Id;
    if generator == 0 {
        generator = counted::autorelease(runtime::alloc_instance(runtime::class_named("SHSignatureGenerator")));
        property_set_object(this, "streamGenerator", generator);
    }
    let kept_session = counted::retain(this);
    let kept_generator = counted::retain(generator);
    done_blocks::run(0, move || {
        append_mono_samples(kept_generator, &mono, sample_rate, true);
        let signature = generator_signature(kept_generator, 0);
        match_signature_against_session(kept_session, signature);
        counted::release(kept_generator);
        counted::release(kept_session);
    });
}

extern "C" fn uttype_signature(_: Class, _: Sel) -> Id {
    let uttype = runtime::class_named("UTType") as Id;
    let identifier = counted::autorelease(string::make("com.apple.shazamkit.shazamsignature"));
    runtime::send(uttype, "typeWithIdentifier:", &[identifier])
}

extern "C" fn uttype_custom_catalog(_: Class, _: Sel) -> Id {
    let uttype = runtime::class_named("UTType") as Id;
    let identifier = counted::autorelease(string::make("com.apple.shazamkit.customcatalog"));
    runtime::send(uttype, "typeWithIdentifier:", &[identifier])
}
