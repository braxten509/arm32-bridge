//! Edits the binary AndroidManifest.xml (Android's compiled XML format).
//!
//! `android:extractNativeLibs`: a game built with it set to false keeps its
//! libraries packed inside the APK, but the bridge and stand-in read the
//! 32-bit originals as files next to them. Setting it to true makes Android
//! unpack them at install time.
//!
//! `android:targetSdkVersion`: Android refuses to install games made for very
//! old versions (Android 17: below 24) unless the installer is the shell or
//! root. Without root the converter raises it to the phone's minimum.
//!
//! Values are changed in place, so nothing else in the file moves.
//!
//! `<provider>`: a content provider starts before any other part of the game,
//! so the converter can add one to set things up first. Adding one rebuilds
//! the file: new strings go at the end of the string pool, so the numbers of
//! the old strings (which the rest of the file refers to) stay the same.
//!
//! The converter's `main.rs` and `bundle.rs` call the public functions here. This file uses `little_endian.rs`
//! for numbers. Main parts, in order: the in-place edits, the string pool reader and writer, the element
//! builders, the package and split name readers, then `add_provider()`. Its tests are in `manifest_tests.rs`.

use crate::little_endian::{read_half, read_word, write_word};

/// Resource ID of the android:extractNativeLibs attribute.
const EXTRACT_NATIVE_LIBS: u32 = 0x0101_04ea;
/// Resource ID of the android:hasCode attribute on `<application>`.
const HAS_CODE: u32 = 0x0101_000c;
const RESOURCE_STRING_POOL_TYPE: u16 = 0x0001;
const RESOURCE_XML_START_NAMESPACE_TYPE: u16 = 0x0100;
const RESOURCE_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;
const RESOURCE_XML_START_ELEMENT_TYPE: u16 = 0x0102;
const RESOURCE_XML_END_ELEMENT_TYPE: u16 = 0x0103;
const TYPE_STRING: u8 = 0x03;
const TYPE_INT_BOOLEAN: u8 = 0x12;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;
/// Resource IDs of android:minSdkVersion and android:targetSdkVersion.
const MIN_SDK_VERSION: u32 = 0x0101_020c;
const TARGET_SDK_VERSION: u32 = 0x0101_0270;
/// Resource IDs of the attributes a provider gets, in the order Android wants
/// them (sorted by ID).
const NAME: u32 = 0x0101_0003;
const EXPORTED: u32 = 0x0101_0010;
const AUTHORITIES: u32 = 0x0101_0018;
const INIT_ORDER: u32 = 0x0101_001a;
const ANDROID_NAMESPACE: &str = "http://schemas.android.com/apk/res/android";
/// String pool flags: strings are UTF-8 (else UTF-16), and strings are sorted.
const UTF8_FLAG: u32 = 0x100;
const SORTED_FLAG: u32 = 0x1;
/// Stands for "no string" in a string index field.
const NO_STRING: u32 = u32::MAX;

/// Calls `visit(resource ID, offset of the typed value)` for every attribute
/// of every element. None if the file isn't compiled XML.
fn attributes(data: &[u8], mut visit: impl FnMut(u32, usize)) -> Option<()> {
    if read_half(data, 0)? != 0x0003 {
        return None;
    }
    let mut resource_ids: Vec<u32> = Vec::new();
    let mut at = read_half(data, 2)? as usize;
    while at + 8 <= data.len() {
        let (kind, header_size, size) = (
            read_half(data, at)?,
            read_half(data, at + 2)? as usize,
            read_word(data, at + 4)? as usize,
        );
        if size < 8 || at + size > data.len() {
            return None;
        }
        match kind {
            RESOURCE_XML_RESOURCE_MAP_TYPE => {
                resource_ids = (at + header_size..at + size)
                    .step_by(4)
                    .filter_map(|i| read_word(data, i))
                    .collect();
            }
            RESOURCE_XML_START_ELEMENT_TYPE => {
                // After the chunk header: namespace, name, then the attribute layout.
                let body = at + header_size;
                let attribute_start = read_half(data, body + 8)? as usize;
                let attribute_size = read_half(data, body + 10)? as usize;
                let attribute_count = read_half(data, body + 12)? as usize;
                for i in 0..attribute_count {
                    let attribute = body + attribute_start + i * attribute_size;
                    let name = read_word(data, attribute + 4)? as usize;
                    // Typed value: size (2), reserved (1), type (1), data (4), after namespace, name, raw string.
                    if let Some(&id) = resource_ids.get(name) {
                        if attribute + 20 <= data.len() {
                            visit(id, attribute + 12);
                        }
                    }
                }
            }
            _ => {}
        }
        at += size;
    }
    Some(())
}

/// Sets every android:extractNativeLibs="false" to true. Returns whether
/// anything changed (None if the file isn't compiled XML).
pub fn extract_native_libs(data: &mut [u8]) -> Option<bool> {
    let mut found = Vec::new();
    attributes(data, |id, value| {
        if id == EXTRACT_NATIVE_LIBS {
            found.push(value);
        }
    })?;
    let mut changed = false;
    for value in found {
        if data[value + 3] == TYPE_INT_BOOLEAN && read_word(data, value + 4)? == 0 {
            data[value + 4..value + 8].copy_from_slice(&u32::MAX.to_le_bytes());
            changed = true;
        }
    }
    Some(changed)
}

/// Whether the manifest explicitly sets `android:hasCode="false"`.
pub fn has_code_false(data: &[u8]) -> bool {
    let mut found = false;
    let _ = attributes(data, |id, value| {
        if id == HAS_CODE && data[value + 3] == TYPE_INT_BOOLEAN && read_word(data, value + 4) == Some(0) {
            found = true;
        }
    });
    found
}

/// The game's effective target Android version: `android:targetSdkVersion`,
/// or `android:minSdkVersion` when no target is set (matching Android).
pub fn target_sdk(data: &[u8]) -> Option<u32> {
    let (mut target, mut min_sdk) = (None, None);
    attributes(data, |id, value| match id {
        TARGET_SDK_VERSION => target = Some(value),
        MIN_SDK_VERSION => min_sdk = Some(value),
        _ => {}
    })?;
    let value = target.or(min_sdk)?;
    if ![TYPE_INT_DEC, TYPE_INT_HEX].contains(&data[value + 3]) {
        return None;
    }
    read_word(data, value + 4)
}

/// Makes the game target at least `minimum`.
///
/// Raises android:targetSdkVersion; without one, Android uses minSdkVersion as the target, so that is raised
/// instead (the phone already runs at least `minimum`).
///
/// Returns the old and new target when it changed, Ok(None) when it was high enough, and Err when there is
/// nothing to change in place (no number to raise).
pub fn raise_target_sdk(data: &mut [u8], minimum: u32) -> Result<Option<(u32, u32)>, &'static str> {
    let (mut target, mut min_sdk) = (None, None);
    attributes(data, |id, value| match id {
        TARGET_SDK_VERSION => target = Some(value),
        MIN_SDK_VERSION => min_sdk = Some(value),
        _ => {}
    })
    .ok_or("the manifest isn't compiled XML")?;
    let value = target
        .or(min_sdk)
        .ok_or("the manifest names no target or minimum Android version")?;
    if ![TYPE_INT_DEC, TYPE_INT_HEX].contains(&data[value + 3]) {
        return Err("the manifest's target Android version isn't a number");
    }
    let old = read_word(data, value + 4).ok_or("the manifest is cut short")?;
    if old >= minimum {
        return Ok(None);
    }
    data[value + 4..value + 8].copy_from_slice(&minimum.to_le_bytes());
    Ok(Some((old, minimum)))
}

/// The string pool chunk, with its strings read into plain text. Offsets
/// count from the start of the chunk.
struct StringPool {
    at: usize,
    size: usize,
    header_size: usize,
    flags: u32,
    strings: Vec<String>,
    style_count: usize,
    strings_start: usize,
    styles_start: usize,
}

/// Reads the string pool chunk at `at`. None if it is broken.
fn read_string_pool(data: &[u8], at: usize) -> Option<StringPool> {
    let header_size = read_half(data, at + 2)? as usize;
    let size = read_word(data, at + 4)? as usize;
    let count = read_word(data, at + 8)? as usize;
    let style_count = read_word(data, at + 12)? as usize;
    let flags = read_word(data, at + 16)?;
    let strings_start = read_word(data, at + 20)? as usize;
    let styles_start = read_word(data, at + 24)? as usize;
    let chunk = data.get(at..at.checked_add(size)?)?;
    let offsets_end = count
        .checked_add(style_count)?
        .checked_mul(4)?
        .checked_add(header_size)?;
    let strings_end = if style_count > 0 { styles_start } else { size };
    if header_size < 28 || offsets_end > size || strings_end > size {
        return None;
    }
    if count > 0 && (strings_start < offsets_end || strings_start > strings_end) {
        return None;
    }
    let string_data = chunk.get(strings_start.min(strings_end)..strings_end)?;
    let utf8 = flags & UTF8_FLAG != 0;
    let strings = (0..count)
        .map(|i| read_string(string_data, read_word(chunk, header_size + 4 * i)? as usize, utf8))
        .collect::<Option<Vec<_>>>()?;
    Some(StringPool {
        at,
        size,
        header_size,
        flags,
        strings,
        style_count,
        strings_start,
        styles_start,
    })
}

/// Reads one string at `at` in the string data.
fn read_string(bytes: &[u8], at: usize, utf8: bool) -> Option<String> {
    if utf8 {
        // Two lengths, in UTF-16 units and then in bytes.
        let (_, at) = utf8_length(bytes, at)?;
        let (length, at) = utf8_length(bytes, at)?;
        Some(String::from_utf8_lossy(bytes.get(at..at.checked_add(length)?)?).into_owned())
    } else {
        // Length in UTF-16 units; a second unit follows when the top bit is set.
        let first = read_half(bytes, at)? as usize;
        let (length, at) = if first & 0x8000 == 0 {
            (first, at + 2)
        } else {
            ((first & 0x7fff) << 16 | read_half(bytes, at + 2)? as usize, at + 4)
        };
        let units: Vec<u16> = bytes
            .get(at..at.checked_add(length.checked_mul(2)?)?)?
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        Some(String::from_utf16_lossy(&units))
    }
}

/// Reads one UTF-8 pool length: one byte, or two when the top bit is set.
/// Returns the length and where the next field starts.
fn utf8_length(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    let first = *bytes.get(at)? as usize;
    if first & 0x80 == 0 {
        return Some((first, at + 1));
    }
    Some(((first & 0x7f) << 8 | *bytes.get(at + 1)? as usize, at + 2))
}

/// Writes one string the way the pool stores it: its lengths, its text, and
/// an ending zero. Lengths must fit in 0x7fff.
fn encode_string(text: &str, utf8: bool) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::new();
    if utf8 {
        for length in [units.len(), text.len()] {
            if length > 0x7f {
                out.push((length >> 8) as u8 | 0x80);
            }
            out.push(length as u8);
        }
        out.extend_from_slice(text.as_bytes());
        out.push(0);
    } else {
        out.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
    }
    out
}

/// Rebuilds the string pool chunk with `added` strings after the old ones.
/// Old strings keep their numbers and bytes. Styles belong to the first
/// strings and their offsets count from the style data, which moves as a
/// whole, so they are copied as they were. The pool is no longer sorted.
fn append_strings(data: &[u8], pool: &StringPool, added: &[String]) -> Vec<u8> {
    let chunk = &data[pool.at..pool.at + pool.size];
    let utf8 = pool.flags & UTF8_FLAG != 0;
    let old_count = pool.strings.len();
    let offsets_end = pool.header_size + 4 * old_count;
    let mut offsets = chunk[pool.header_size..offsets_end].to_vec();
    let style_offsets = &chunk[offsets_end..offsets_end + 4 * pool.style_count];
    let strings_end = if pool.style_count > 0 {
        pool.styles_start
    } else {
        pool.size
    };
    let mut string_data = if old_count > 0 {
        chunk[pool.strings_start..strings_end].to_vec()
    } else {
        Vec::new()
    };
    for text in added {
        offsets.extend_from_slice(&(string_data.len() as u32).to_le_bytes());
        string_data.extend(encode_string(text, utf8));
    }
    while string_data.len() % 4 != 0 {
        string_data.push(0);
    }
    let style_data = if pool.style_count > 0 {
        &chunk[pool.styles_start..]
    } else {
        &[][..]
    };
    let strings_start = pool.header_size + offsets.len() + style_offsets.len();
    let styles_start = if pool.style_count > 0 {
        strings_start + string_data.len()
    } else {
        0
    };

    let mut out = chunk[..pool.header_size].to_vec();
    out.extend(offsets);
    out.extend_from_slice(style_offsets);
    out.extend(string_data);
    out.extend_from_slice(style_data);
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
    let size = out.len() as u32;
    write_word(&mut out, 4, size);
    write_word(&mut out, 8, (old_count + added.len()) as u32);
    write_word(&mut out, 16, pool.flags & !SORTED_FLAG);
    write_word(&mut out, 20, strings_start as u32);
    write_word(&mut out, 24, styles_start as u32);
    out
}

/// One attribute of an element: namespace, name, raw string value (or
/// NO_STRING), value type, and value. Names and strings are string numbers.
type Attribute = (u32, u32, u32, u8, u32);

/// Builds a start element chunk (no namespace, no comment).
fn start_element(line: u32, name: u32, attributes: &[Attribute]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&RESOURCE_XML_START_ELEMENT_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&(36 + 20 * attributes.len() as u32).to_le_bytes());
    for field in [line, NO_STRING, NO_STRING, name] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    // Attributes start 20 bytes in and take 20 bytes each; no id, class or style attribute.
    for field in [20u16, 20, attributes.len() as u16, 0, 0, 0] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    for &(namespace, name, raw, kind, value) in attributes {
        for field in [namespace, name, raw] {
            out.extend_from_slice(&field.to_le_bytes());
        }
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&[0, kind]);
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

/// Builds an end element chunk (no namespace, no comment).
fn end_element(line: u32, name: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&RESOURCE_XML_END_ELEMENT_TYPE.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(&24u32.to_le_bytes());
    for field in [line, NO_STRING, NO_STRING, name] {
        out.extend_from_slice(&field.to_le_bytes());
    }
    out
}

/// The `package` attribute of `<manifest>`: the app's package name.
pub fn package_name(data: &[u8]) -> Option<String> {
    manifest_attribute(data, "package")
}

/// The `split` attribute of `<manifest>`: set in every piece of a split app
/// except the base one (feature pieces carry code too, so this tells them apart).
pub fn split_name(data: &[u8]) -> Option<String> {
    manifest_attribute(data, "split")
}

/// A plain (namespace-less) attribute of the `<manifest>` element, by name.
fn manifest_attribute(data: &[u8], wanted: &str) -> Option<String> {
    if read_half(data, 0)? != 0x0003 {
        return None;
    }
    let mut pool = None;
    let mut at = read_half(data, 2)? as usize;
    while at + 8 <= data.len() {
        let (kind, header_size, size) = (
            read_half(data, at)?,
            read_half(data, at + 2)? as usize,
            read_word(data, at + 4)? as usize,
        );
        if size < 8 || at + size > data.len() {
            return None;
        }
        match kind {
            RESOURCE_STRING_POOL_TYPE if pool.is_none() => pool = Some(read_string_pool(data, at)?),
            RESOURCE_XML_START_ELEMENT_TYPE => {
                let strings = &pool.as_ref()?.strings;
                let text = |number: u32| strings.get(number as usize).cloned();
                let body = at + header_size;
                if text(read_word(data, body + 4)?)? != "manifest" {
                    return None;
                }
                let attribute_start = read_half(data, body + 8)? as usize;
                let attribute_size = read_half(data, body + 10)? as usize;
                for i in 0..read_half(data, body + 12)? as usize {
                    let attribute = body + attribute_start + i * attribute_size;
                    if text(read_word(data, attribute + 4)?).as_deref() == Some(wanted) {
                        return match *data.get(attribute + 15)? {
                            TYPE_STRING => text(read_word(data, attribute + 16)?),
                            _ => text(read_word(data, attribute + 8)?),
                        };
                    }
                }
                return None;
            }
            _ => {}
        }
        at += size;
    }
    None
}

/// The number of a string with this text, adding it at the end if there is none.
fn string_number(strings: &mut Vec<String>, text: &str) -> u32 {
    match strings.iter().position(|string| string == text) {
        Some(number) => number as u32,
        None => {
            strings.push(text.to_string());
            (strings.len() - 1) as u32
        }
    }
}

/// Adds the startup provider as the first thing inside `<application>`.
///
/// The provider is `<provider android:name=class android:authorities=authority android:exported="false"
/// android:initOrder="2147483647"/>`. The highest init order makes Android start it before the game's own
/// providers.
///
/// Returns the file unchanged when a provider with this name is already there, so converting twice is safe.
/// Err when the file isn't compiled XML or has no `<application>`.
pub fn add_provider(data: &[u8], class: &str, authority: &str) -> Result<Vec<u8>, &'static str> {
    let not_xml = "the manifest isn't compiled XML";
    if class.len() > 0x7fff || authority.len() > 0x7fff {
        return Err("the provider's name is too long");
    }
    if read_half(data, 0) != Some(0x0003) {
        return Err(not_xml);
    }
    let file_header_size = read_half(data, 2).ok_or(not_xml)? as usize;
    if !(8..=data.len()).contains(&file_header_size) {
        return Err(not_xml);
    }
    // Every chunk: where it starts, its type, header size and size.
    let mut chunks = Vec::new();
    let mut at = file_header_size;
    while at + 8 <= data.len() {
        let (kind, header_size, size) = (read_half(data, at), read_half(data, at + 2), read_word(data, at + 4));
        let (kind, header_size, size) = (
            kind.ok_or(not_xml)?,
            header_size.ok_or(not_xml)? as usize,
            size.ok_or(not_xml)? as usize,
        );
        if size < 8 || header_size > size || at + size > data.len() {
            return Err(not_xml);
        }
        chunks.push((at, kind, header_size, size));
        at += size;
    }
    let tail = at;

    let &(pool_at, ..) = chunks
        .iter()
        .find(|chunk| chunk.1 == RESOURCE_STRING_POOL_TYPE)
        .ok_or(not_xml)?;
    let pool = read_string_pool(data, pool_at).ok_or("the manifest's string pool is broken")?;
    let text = |number: u32| pool.strings.get(number as usize).map(String::as_str);
    let map_chunk = chunks
        .iter()
        .find(|chunk| chunk.1 == RESOURCE_XML_RESOURCE_MAP_TYPE)
        .copied();
    let resource_ids: Vec<u32> = match map_chunk {
        Some((at, _, header_size, size)) => (at + header_size..at + size)
            .step_by(4)
            .filter_map(|i| read_word(data, i))
            .collect(),
        None => Vec::new(),
    };

    let mut android = None;
    let mut application = None;
    for &(at, kind, header_size, size) in &chunks {
        let body = at + header_size;
        match kind {
            RESOURCE_XML_START_NAMESPACE_TYPE if android.is_none() => {
                let uri = read_word(data, body + 4).ok_or(not_xml)?;
                if text(uri) == Some(ANDROID_NAMESPACE) {
                    android = Some(uri);
                }
            }
            RESOURCE_XML_START_ELEMENT_TYPE => {
                let name = text(read_word(data, body + 4).ok_or(not_xml)?);
                if name == Some("application") && application.is_none() {
                    application = Some((at + size, read_word(data, at + 8).ok_or(not_xml)?));
                }
                if name != Some("provider") {
                    continue;
                }
                let attribute_start = read_half(data, body + 8).ok_or(not_xml)? as usize;
                let attribute_size = read_half(data, body + 10).ok_or(not_xml)? as usize;
                let attribute_count = read_half(data, body + 12).ok_or(not_xml)? as usize;
                for i in 0..attribute_count {
                    let attribute = body + attribute_start + i * attribute_size;
                    let name = read_word(data, attribute + 4).ok_or(not_xml)? as usize;
                    if resource_ids.get(name) != Some(&NAME) {
                        continue;
                    }
                    let value = match data.get(attribute + 15) {
                        Some(&TYPE_STRING) => read_word(data, attribute + 16),
                        _ => read_word(data, attribute + 8),
                    };
                    if value.and_then(text) == Some(class) {
                        return Ok(data.to_vec());
                    }
                }
            }
            _ => {}
        }
    }
    let android = android.ok_or("the manifest doesn't declare the android namespace")?;
    let (application_end, line) = application.ok_or("the manifest has no <application>")?;

    // Attribute names need their resource ID in the resource map. An old
    // string only counts if the map gives it the right ID; otherwise a new
    // copy goes at the end and the map grows to reach it.
    let mut strings = pool.strings.clone();
    let mut new_resource_ids = resource_ids.clone();
    let mut names = [0u32; 4];
    let wanted = [
        ("name", NAME),
        ("exported", EXPORTED),
        ("authorities", AUTHORITIES),
        ("initOrder", INIT_ORDER),
    ];
    for (slot, (name, id)) in names.iter_mut().zip(wanted) {
        let number = match (0..strings.len()).find(|&i| strings[i] == name && resource_ids.get(i) == Some(&id)) {
            Some(number) => number,
            None => {
                strings.push(name.to_string());
                strings.len() - 1
            }
        };
        if new_resource_ids.len() <= number {
            new_resource_ids.resize(number + 1, 0);
        }
        new_resource_ids[number] = id;
        *slot = number as u32;
    }
    let provider = string_number(&mut strings, "provider");
    let class = string_number(&mut strings, class);
    let authority = string_number(&mut strings, authority);

    let mut provider_chunks = start_element(
        line,
        provider,
        &[
            (android, names[0], class, TYPE_STRING, class),
            (android, names[1], NO_STRING, TYPE_INT_BOOLEAN, 0),
            (android, names[2], authority, TYPE_STRING, authority),
            (android, names[3], NO_STRING, TYPE_INT_DEC, i32::MAX as u32),
        ],
    );
    provider_chunks.extend(end_element(line, provider));

    let pool_chunk = if strings.len() == pool.strings.len() {
        data[pool.at..pool.at + pool.size].to_vec()
    } else {
        append_strings(data, &pool, &strings[pool.strings.len()..])
    };
    let mut map = Vec::new();
    map.extend_from_slice(&RESOURCE_XML_RESOURCE_MAP_TYPE.to_le_bytes());
    map.extend_from_slice(&8u16.to_le_bytes());
    map.extend_from_slice(&(8 + 4 * new_resource_ids.len() as u32).to_le_bytes());
    for id in &new_resource_ids {
        map.extend_from_slice(&id.to_le_bytes());
    }

    let mut out = data[..file_header_size].to_vec();
    for &(at, _, _, size) in &chunks {
        if at == pool_at {
            out.extend_from_slice(&pool_chunk);
            if map_chunk.is_none() {
                out.extend_from_slice(&map);
            }
        } else if Some(at) == map_chunk.map(|chunk| chunk.0) {
            out.extend_from_slice(&map);
        } else {
            out.extend_from_slice(&data[at..at + size]);
        }
        if at + size == application_end {
            out.extend_from_slice(&provider_chunks);
        }
    }
    out.extend_from_slice(&data[tail..]);
    let size = out.len() as u32;
    write_word(&mut out, 4, size);
    Ok(out)
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
