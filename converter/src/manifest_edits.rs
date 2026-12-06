//! Structural edits and Android 9+/10+ compatibility injections for compiled AndroidManifest.xml files.
//!
//! Used by `manifest.rs` (`add_provider`), `rewrite.rs`, and `raise_target.rs`. Uses the string-pool and element
//! encoders in `manifest.rs` plus `little_endian.rs` for binary numbers.
//!
//! Main parts, in order: Android attribute resource ID constants, `AddedApplicationFlags` and `ParsedManifest`,
//! `add_uses_library()`, `add_application_compat_flags()`, the shared manifest parser and rebuilder, and the
//! raw 20-byte attribute encoder.

use crate::little_endian::{read_half, read_word, write_half, write_word};
use crate::manifest::{
    append_strings, end_element, read_string_pool, start_element, string_number, StringPool, ANDROID_NAMESPACE, NAME,
    NOT_COMPILED_XML, NO_STRING, RESOURCE_STRING_POOL_TYPE, RESOURCE_XML_RESOURCE_MAP_TYPE,
    RESOURCE_XML_START_ELEMENT_TYPE, RESOURCE_XML_START_NAMESPACE_TYPE, TYPE_INT_BOOLEAN, TYPE_STRING,
};

/// Resource ID of `android:value` on `<meta-data>`.
const VALUE_ATTRIBUTE: u32 = 0x0101_0024;
/// Resource ID of `android:required` on `<uses-library>`.
const REQUIRED: u32 = 0x0101_028e;
/// Resource ID of `android:usesCleartextTraffic` on `<application>`.
const USES_CLEARTEXT_TRAFFIC: u32 = 0x0101_04ec;
/// Resource ID of `android:networkSecurityConfig` on `<application>`.
const NETWORK_SECURITY_CONFIG: u32 = 0x0101_0527;
/// Resource ID of `android:requestLegacyExternalStorage` on `<application>`.
const REQUEST_LEGACY_EXTERNAL_STORAGE: u32 = 0x0101_0603;
/// Byte length of one compiled XML attribute record.
const ATTRIBUTE_RECORD_SIZE: usize = 20;
/// Typed-value header size in a compiled XML attribute.
const TYPED_VALUE_SIZE: u16 = 8;

/// Which compatibility attributes were newly added to `<application>`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct AddedApplicationFlags {
    pub cleartext_traffic: bool,
    pub legacy_external_storage: bool,
}

/// Location and header details of the first `<application>` start-element chunk.
#[derive(Clone, Copy)]
pub(crate) struct ApplicationChunk {
    pub(crate) start: usize,
    pub(crate) header_size: usize,
    pub(crate) size: usize,
    pub(crate) line: u32,
}

/// Parsed chunks, string pool, resource map, android namespace and `<application>` anchor of a manifest.
pub(crate) struct ParsedManifest {
    pub(crate) file_header_size: usize,
    pub(crate) chunks: Vec<(usize, u16, usize, usize)>,
    pub(crate) tail: usize,
    pub(crate) pool_offset: usize,
    pub(crate) pool: StringPool,
    pub(crate) map_chunk: Option<(usize, u16, usize, usize)>,
    pub(crate) resource_ids: Vec<u32>,
    pub(crate) android_namespace: u32,
    pub(crate) application: ApplicationChunk,
}

/// One 20-byte attribute record inside `<application>`, remembering its original index so `idIndex`,
/// `classIndex`, and `styleIndex` stay valid after inserting new attributes in sorted resource-ID order.
struct AttributeRecord {
    original_index: Option<usize>,
    resource_id: u32,
    raw_bytes: [u8; ATTRIBUTE_RECORD_SIZE],
}

/// Inserts `<uses-library android:name=library_name android:required=required />` inside `<application>`.
///
/// Returns the manifest unchanged when a `<uses-library>` with the same `android:name` is already present, so
/// converting or raising targetSdk twice is safe.
pub fn add_uses_library(data: &[u8], library_name: &str, required: bool) -> Result<Vec<u8>, &'static str> {
    if library_name.len() > 0x7fff {
        return Err("the uses-library name is too long");
    }
    let parsed = parse_manifest(data)?;
    if has_element_with_name(data, &parsed, "uses-library", library_name)? {
        return Ok(data.to_vec());
    }

    let mut strings = parsed.pool.strings.clone();
    let mut new_resource_ids = parsed.resource_ids.clone();
    let name_index = ensure_attribute_name(&mut strings, &mut new_resource_ids, "name", NAME);
    let required_index = ensure_attribute_name(&mut strings, &mut new_resource_ids, "required", REQUIRED);
    let element_tag = string_number(&mut strings, "uses-library");
    let library_value = string_number(&mut strings, library_name);

    let android = parsed.android_namespace;
    let line = parsed.application.line;
    let required_data = if required { u32::MAX } else { 0 };
    let mut element_chunks = start_element(
        line,
        element_tag,
        &[
            (android, name_index, library_value, TYPE_STRING, library_value),
            (android, required_index, NO_STRING, TYPE_INT_BOOLEAN, required_data),
        ],
    );
    element_chunks.extend(end_element(line, element_tag));

    Ok(rebuild_manifest(
        data,
        &parsed,
        &strings,
        &new_resource_ids,
        None,
        Some(&element_chunks),
    ))
}

/// Inserts `<meta-data android:name=meta_name android:value=meta_value />` inside `<application>`.
///
/// Returns the manifest unchanged when a `<meta-data>` element with the same `android:name` is
/// already present so re-converting an APK stays idempotent.
pub fn add_application_meta_data(data: &[u8], meta_name: &str, meta_value: &str) -> Result<Vec<u8>, &'static str> {
    if meta_name.len() > 0x7fff || meta_value.len() > 0x7fff {
        return Err("the meta-data name or value is too long");
    }
    let parsed = parse_manifest(data)?;
    if has_element_with_name(data, &parsed, "meta-data", meta_name)? {
        return Ok(data.to_vec());
    }

    let mut strings = parsed.pool.strings.clone();
    let mut new_resource_ids = parsed.resource_ids.clone();
    let name_index = ensure_attribute_name(&mut strings, &mut new_resource_ids, "name", NAME);
    let value_index = ensure_attribute_name(&mut strings, &mut new_resource_ids, "value", VALUE_ATTRIBUTE);
    let element_tag = string_number(&mut strings, "meta-data");
    let name_value = string_number(&mut strings, meta_name);
    let value_string = string_number(&mut strings, meta_value);

    let android = parsed.android_namespace;
    let line = parsed.application.line;
    let mut element_chunks = start_element(
        line,
        element_tag,
        &[
            (android, name_index, name_value, TYPE_STRING, name_value),
            (android, value_index, value_string, TYPE_STRING, value_string),
        ],
    );
    element_chunks.extend(end_element(line, element_tag));

    Ok(rebuild_manifest(
        data,
        &parsed,
        &strings,
        &new_resource_ids,
        None,
        Some(&element_chunks),
    ))
}

/// Adds `android:usesCleartextTraffic="true"` and/or `android:requestLegacyExternalStorage="true"` to `<application>`.
///
/// Existing attributes are preserved untouched. `usesCleartextTraffic` is skipped when `<application>` already
/// sets `usesCleartextTraffic` or `networkSecurityConfig`. `requestLegacyExternalStorage` is skipped when
/// already set.
pub fn add_application_compat_flags(
    data: &[u8],
    add_cleartext: bool,
    add_legacy_storage: bool,
) -> Result<(Vec<u8>, AddedApplicationFlags), &'static str> {
    if !add_cleartext && !add_legacy_storage {
        return Ok((data.to_vec(), AddedApplicationFlags::default()));
    }
    let parsed = parse_manifest(data)?;
    let start = parsed.application.start;
    let header_size = parsed.application.header_size;
    let size = parsed.application.size;
    let body = start + header_size;
    if body + ATTRIBUTE_RECORD_SIZE > start + size {
        return Err(NOT_COMPILED_XML);
    }

    let attribute_start = read_half(data, body + 8).ok_or(NOT_COMPILED_XML)? as usize;
    let attribute_size = read_half(data, body + 10).ok_or(NOT_COMPILED_XML)? as usize;
    let attribute_count = read_half(data, body + 12).ok_or(NOT_COMPILED_XML)? as usize;
    let id_index = read_half(data, body + 14).ok_or(NOT_COMPILED_XML)?;
    let class_index = read_half(data, body + 16).ok_or(NOT_COMPILED_XML)?;
    let style_index = read_half(data, body + 18).ok_or(NOT_COMPILED_XML)?;

    if attribute_start < ATTRIBUTE_RECORD_SIZE || attribute_size != ATTRIBUTE_RECORD_SIZE {
        return Err(NOT_COMPILED_XML);
    }
    let attributes_begin = body.checked_add(attribute_start).ok_or(NOT_COMPILED_XML)?;
    let attributes_end = attribute_count
        .checked_mul(ATTRIBUTE_RECORD_SIZE)
        .and_then(|bytes| attributes_begin.checked_add(bytes))
        .ok_or(NOT_COMPILED_XML)?;
    if attributes_end > start + size {
        return Err(NOT_COMPILED_XML);
    }

    let mut records = Vec::with_capacity(attribute_count + 2);
    for i in 0..attribute_count {
        let entry_offset = attributes_begin + i * ATTRIBUTE_RECORD_SIZE;
        let name_index = read_word(data, entry_offset + 4).ok_or(NOT_COMPILED_XML)? as usize;
        let resource_id = parsed.resource_ids.get(name_index).copied().unwrap_or(0);
        let mut raw_bytes = [0u8; ATTRIBUTE_RECORD_SIZE];
        raw_bytes.copy_from_slice(&data[entry_offset..entry_offset + ATTRIBUTE_RECORD_SIZE]);
        records.push(AttributeRecord {
            original_index: Some(i),
            resource_id,
            raw_bytes,
        });
    }

    let has_cleartext_or_config = records
        .iter()
        .any(|record| record.resource_id == USES_CLEARTEXT_TRAFFIC || record.resource_id == NETWORK_SECURITY_CONFIG);
    let has_legacy_storage = records
        .iter()
        .any(|record| record.resource_id == REQUEST_LEGACY_EXTERNAL_STORAGE);

    let added = AddedApplicationFlags {
        cleartext_traffic: add_cleartext && !has_cleartext_or_config,
        legacy_external_storage: add_legacy_storage && !has_legacy_storage,
    };
    if !added.cleartext_traffic && !added.legacy_external_storage {
        return Ok((data.to_vec(), added));
    }

    let mut strings = parsed.pool.strings.clone();
    let mut new_resource_ids = parsed.resource_ids.clone();
    let mut additions: Vec<(&str, u32)> = Vec::new();
    if added.cleartext_traffic {
        additions.push(("usesCleartextTraffic", USES_CLEARTEXT_TRAFFIC));
    }
    if added.legacy_external_storage {
        additions.push(("requestLegacyExternalStorage", REQUEST_LEGACY_EXTERNAL_STORAGE));
    }
    if attribute_count + additions.len() > u16::MAX as usize {
        return Err("the manifest has too many application attributes");
    }

    for (attribute_name, resource_id) in additions {
        let name_index = ensure_attribute_name(&mut strings, &mut new_resource_ids, attribute_name, resource_id);
        let raw_bytes = encode_boolean_attribute(parsed.android_namespace, name_index, true);
        let insert_index = records
            .iter()
            .position(|record| record.resource_id == 0 || record.resource_id > resource_id)
            .unwrap_or(records.len());
        records.insert(
            insert_index,
            AttributeRecord {
                original_index: None,
                resource_id,
                raw_bytes,
            },
        );
    }

    let remap_one_based = |old_index: u16| -> u16 {
        if old_index == 0 {
            return 0;
        }
        let target = (old_index - 1) as usize;
        records
            .iter()
            .position(|record| record.original_index == Some(target))
            .map_or(old_index, |new_index| (new_index + 1) as u16)
    };

    let mut replacement = data[start..attributes_begin].to_vec();
    for record in &records {
        replacement.extend_from_slice(&record.raw_bytes);
    }
    replacement.extend_from_slice(&data[attributes_end..start + size]);

    let new_size = replacement.len() as u32;
    write_word(&mut replacement, 4, new_size);
    write_half(&mut replacement, header_size + 12, records.len() as u16);
    write_half(&mut replacement, header_size + 14, remap_one_based(id_index));
    write_half(&mut replacement, header_size + 16, remap_one_based(class_index));
    write_half(&mut replacement, header_size + 18, remap_one_based(style_index));

    let rebuilt = rebuild_manifest(data, &parsed, &strings, &new_resource_ids, Some(&replacement), None);
    Ok((rebuilt, added))
}

/// Parses a compiled manifest into its chunks, string pool, resource map, android namespace and `<application>`.
pub(crate) fn parse_manifest(data: &[u8]) -> Result<ParsedManifest, &'static str> {
    if read_half(data, 0) != Some(0x0003) {
        return Err(NOT_COMPILED_XML);
    }
    let file_header_size = read_half(data, 2).ok_or(NOT_COMPILED_XML)? as usize;
    let xml_size = read_word(data, 4).ok_or(NOT_COMPILED_XML)? as usize;
    if file_header_size < 8 || xml_size < file_header_size || xml_size > data.len() {
        return Err(NOT_COMPILED_XML);
    }
    let mut chunks = Vec::new();
    let mut chunk_offset = file_header_size;
    while chunk_offset + 8 <= xml_size {
        let kind = read_half(data, chunk_offset).ok_or(NOT_COMPILED_XML)?;
        let header_size = read_half(data, chunk_offset + 2).ok_or(NOT_COMPILED_XML)? as usize;
        let size = read_word(data, chunk_offset + 4).ok_or(NOT_COMPILED_XML)? as usize;
        if size < 8 || header_size < 8 || header_size > size || chunk_offset + size > xml_size {
            return Err(NOT_COMPILED_XML);
        }
        chunks.push((chunk_offset, kind, header_size, size));
        chunk_offset += size;
    }
    let tail = chunk_offset;
    let &(pool_offset, ..) = chunks
        .iter()
        .find(|chunk| chunk.1 == RESOURCE_STRING_POOL_TYPE)
        .ok_or(NOT_COMPILED_XML)?;
    let pool = read_string_pool(data, pool_offset).ok_or("the manifest's string pool is broken")?;
    let map_chunk = chunks
        .iter()
        .find(|chunk| chunk.1 == RESOURCE_XML_RESOURCE_MAP_TYPE)
        .copied();
    let resource_ids: Vec<u32> = match map_chunk {
        Some((map_offset, _, header_size, size)) => {
            if !(size - header_size).is_multiple_of(4) {
                return Err(NOT_COMPILED_XML);
            }
            (map_offset + header_size..map_offset + size)
                .step_by(4)
                .map(|entry_offset| read_word(data, entry_offset).ok_or(NOT_COMPILED_XML))
                .collect::<Result<Vec<_>, _>>()?
        }
        None => Vec::new(),
    };

    let text = |number: u32| pool.strings.get(number as usize).map(String::as_str);
    let mut android_namespace = None;
    let mut application = None;
    for &(chunk_offset, kind, header_size, size) in &chunks {
        let body = chunk_offset + header_size;
        match kind {
            RESOURCE_XML_START_NAMESPACE_TYPE if android_namespace.is_none() => {
                if body + 8 > chunk_offset + size {
                    return Err(NOT_COMPILED_XML);
                }
                let uri = read_word(data, body + 4).ok_or(NOT_COMPILED_XML)?;
                if text(uri) == Some(ANDROID_NAMESPACE) {
                    android_namespace = Some(uri);
                }
            }
            RESOURCE_XML_START_ELEMENT_TYPE if application.is_none() => {
                if header_size < 12 || body + ATTRIBUTE_RECORD_SIZE > chunk_offset + size {
                    return Err(NOT_COMPILED_XML);
                }
                let name = text(read_word(data, body + 4).ok_or(NOT_COMPILED_XML)?);
                if name == Some("application") {
                    let line = read_word(data, chunk_offset + 8).ok_or(NOT_COMPILED_XML)?;
                    application = Some(ApplicationChunk {
                        start: chunk_offset,
                        header_size,
                        size,
                        line,
                    });
                }
            }
            _ => {}
        }
    }
    let android_namespace = android_namespace.ok_or("the manifest doesn't declare the android namespace")?;
    let application = application.ok_or("the manifest has no <application>")?;
    Ok(ParsedManifest {
        file_header_size,
        chunks,
        tail,
        pool_offset,
        pool,
        map_chunk,
        resource_ids,
        android_namespace,
        application,
    })
}

/// True when any element named `tag` already carries `android:name` equal to `wanted_name`.
pub(crate) fn has_element_with_name(
    data: &[u8],
    parsed: &ParsedManifest,
    tag: &str,
    wanted_name: &str,
) -> Result<bool, &'static str> {
    let text = |number: u32| parsed.pool.strings.get(number as usize).map(String::as_str);
    for &(chunk_offset, kind, header_size, size) in &parsed.chunks {
        if kind != RESOURCE_XML_START_ELEMENT_TYPE {
            continue;
        }
        let body = chunk_offset + header_size;
        if body + ATTRIBUTE_RECORD_SIZE > chunk_offset + size {
            return Err(NOT_COMPILED_XML);
        }
        if text(read_word(data, body + 4).ok_or(NOT_COMPILED_XML)?) != Some(tag) {
            continue;
        }
        let attribute_start = read_half(data, body + 8).ok_or(NOT_COMPILED_XML)? as usize;
        let attribute_size = read_half(data, body + 10).ok_or(NOT_COMPILED_XML)? as usize;
        let attribute_count = read_half(data, body + 12).ok_or(NOT_COMPILED_XML)? as usize;
        if attribute_size < ATTRIBUTE_RECORD_SIZE
            || attribute_count
                .checked_mul(attribute_size)
                .and_then(|bytes| body.checked_add(attribute_start)?.checked_add(bytes))
                .is_none_or(|end| end > chunk_offset + size)
        {
            return Err(NOT_COMPILED_XML);
        }
        for i in 0..attribute_count {
            let attribute = body + attribute_start + i * attribute_size;
            let name = read_word(data, attribute + 4).ok_or(NOT_COMPILED_XML)? as usize;
            if parsed.resource_ids.get(name) != Some(&NAME) {
                continue;
            }
            let value = match data.get(attribute + 15) {
                Some(&TYPE_STRING) => read_word(data, attribute + 16),
                _ => read_word(data, attribute + 8),
            };
            if value.and_then(text) == Some(wanted_name) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Returns the string index of attribute `name` mapped to `resource_id`, appending a new entry when needed.
pub(crate) fn ensure_attribute_name(
    strings: &mut Vec<String>,
    resource_ids: &mut Vec<u32>,
    name: &str,
    resource_id: u32,
) -> u32 {
    let number = match (0..strings.len()).find(|&i| strings[i] == name && resource_ids.get(i) == Some(&resource_id)) {
        Some(number) => number,
        None => {
            strings.push(name.to_string());
            strings.len() - 1
        }
    };
    if resource_ids.len() <= number {
        resource_ids.resize(number + 1, 0);
    }
    resource_ids[number] = resource_id;
    number as u32
}

/// Rebuilds the compiled manifest with updated string pool, resource map, `<application>` chunk or children.
pub(crate) fn rebuild_manifest(
    data: &[u8],
    parsed: &ParsedManifest,
    strings: &[String],
    new_resource_ids: &[u32],
    replacement_application: Option<&[u8]>,
    inserted_children: Option<&[u8]>,
) -> Vec<u8> {
    let pool_chunk = if strings.len() == parsed.pool.strings.len() {
        data[parsed.pool.at..parsed.pool.at + parsed.pool.size].to_vec()
    } else {
        append_strings(data, &parsed.pool, &strings[parsed.pool.strings.len()..])
    };
    let mut map = Vec::new();
    map.extend_from_slice(&RESOURCE_XML_RESOURCE_MAP_TYPE.to_le_bytes());
    map.extend_from_slice(&8u16.to_le_bytes());
    map.extend_from_slice(&(8 + 4 * new_resource_ids.len() as u32).to_le_bytes());
    for id in new_resource_ids {
        map.extend_from_slice(&id.to_le_bytes());
    }

    let mut output = data[..parsed.file_header_size].to_vec();
    for &(chunk_offset, _, _, size) in &parsed.chunks {
        if chunk_offset == parsed.pool_offset {
            output.extend_from_slice(&pool_chunk);
            if parsed.map_chunk.is_none() {
                output.extend_from_slice(&map);
            }
        } else if Some(chunk_offset) == parsed.map_chunk.map(|chunk| chunk.0) {
            output.extend_from_slice(&map);
        } else if chunk_offset == parsed.application.start {
            if let Some(replacement) = replacement_application {
                output.extend_from_slice(replacement);
            } else {
                output.extend_from_slice(&data[chunk_offset..chunk_offset + size]);
            }
            if let Some(children) = inserted_children {
                output.extend_from_slice(children);
            }
        } else {
            output.extend_from_slice(&data[chunk_offset..chunk_offset + size]);
        }
    }
    let size = output.len() as u32;
    write_word(&mut output, 4, size);
    output.extend_from_slice(&data[parsed.tail..]);
    output
}

/// Encodes one 20-byte compiled XML boolean attribute (`true` is `u32::MAX`, `false` is `0`).
fn encode_boolean_attribute(namespace: u32, name_index: u32, value: bool) -> [u8; ATTRIBUTE_RECORD_SIZE] {
    let mut raw = [0u8; ATTRIBUTE_RECORD_SIZE];
    write_word(&mut raw, 0, namespace);
    write_word(&mut raw, 4, name_index);
    write_word(&mut raw, 8, NO_STRING);
    write_half(&mut raw, 12, TYPED_VALUE_SIZE);
    raw[14] = 0;
    raw[15] = TYPE_INT_BOOLEAN;
    write_word(&mut raw, 16, if value { u32::MAX } else { 0 });
    raw
}
