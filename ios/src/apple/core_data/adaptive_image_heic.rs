//! ISO BMFF HEIC container and EXIF/XMP metadata reader for `NSAdaptiveImageGlyph`.
//!
//! Used by `super::adaptive_image_glyph`. Validates that image bytes are a HEIC/HEIF container
//! (`ftyp` box with a HEIC/HEIF brand) and extracts the glyph's `contentIdentifier` (EXIF
//! `ImageUniqueID` or XMP `exif:ImageUniqueID`/`xmp:Identifier`) and `contentDescription` (EXIF
//! `ImageDescription` or XMP `dc:description`/`tiff:ImageDescription`).
//!
//! Main parts, in order: HEIC/EXIF/XMP constants, `parse_heic_glyph_metadata`, ISO BMFF box
//! readers (`iinf`, `iloc`), TIFF/EXIF IFD walker, and XMP XML text extractors.

use std::collections::HashMap;

const HEIC_BRANDS: [[u8; 4]; 10] = [
    *b"heic", *b"heix", *b"hevc", *b"hevx", *b"heim", *b"heis", *b"hevm", *b"hevs", *b"mif1", *b"msf1",
];
const XMP_UUID: [u8; 16] = [
    0xBE, 0x7A, 0xCF, 0xCB, 0x97, 0xA9, 0x42, 0xE8, 0x9C, 0x71, 0x99, 0x94, 0x91, 0xE3, 0xAF, 0xAC,
];

const TAG_IMAGE_DESCRIPTION: u16 = 0x010E;
const TAG_EXIF_IFD_POINTER: u16 = 0x8769;
const TAG_IMAGE_UNIQUE_ID: u16 = 0xA420;

struct BoxSlice<'a> {
    kind: [u8; 4],
    payload: &'a [u8],
}

/// Validates a HEIC adaptive image glyph container and reads its EXIF/XMP identifier and description.
pub(super) fn parse_heic_glyph_metadata(file: &[u8]) -> Option<(String, String)> {
    let mut cursor = 0usize;
    let first = next_box(file, &mut cursor)?;
    if &first.kind != b"ftyp" || !has_heic_brand(first.payload) {
        return None;
    }
    let mut identifier = None;
    let mut description = None;
    while let Some(entry) = next_box(file, &mut cursor) {
        if &entry.kind == b"meta" && entry.payload.len() >= 4 {
            scan_meta_box(file, &entry.payload[4..], &mut identifier, &mut description);
        } else if &entry.kind == b"uuid" && entry.payload.starts_with(&XMP_UUID) {
            parse_xmp_metadata(&entry.payload[16..], &mut identifier, &mut description);
        }
    }
    let resolved_id = identifier.filter(|value| !value.is_empty())?;
    Some((resolved_id, description.unwrap_or_default()))
}

fn next_box<'a>(bytes: &'a [u8], cursor: &mut usize) -> Option<BoxSlice<'a>> {
    if *cursor + 8 > bytes.len() {
        return None;
    }
    let raw_size = u32::from_be_bytes([
        bytes[*cursor],
        bytes[*cursor + 1],
        bytes[*cursor + 2],
        bytes[*cursor + 3],
    ]);
    let kind = [
        bytes[*cursor + 4],
        bytes[*cursor + 5],
        bytes[*cursor + 6],
        bytes[*cursor + 7],
    ];
    let (header_size, total_size) = match raw_size {
        0 => (8usize, bytes.len() - *cursor),
        1 => {
            let mut wide_cursor = *cursor + 8;
            let wide = read_be_uint(bytes, &mut wide_cursor, 8)?;
            (16usize, wide)
        }
        other => (8usize, other as usize),
    };
    if total_size < header_size || *cursor + total_size > bytes.len() {
        return None;
    }
    let payload = &bytes[*cursor + header_size..*cursor + total_size];
    *cursor += total_size;
    Some(BoxSlice { kind, payload })
}

fn has_heic_brand(ftyp_payload: &[u8]) -> bool {
    if ftyp_payload.len() < 8 {
        return false;
    }
    let major = &ftyp_payload[0..4];
    if HEIC_BRANDS.iter().any(|brand| brand == major) {
        return true;
    }
    let mut offset = 8usize;
    while offset + 4 <= ftyp_payload.len() {
        let compat = &ftyp_payload[offset..offset + 4];
        if HEIC_BRANDS.iter().any(|brand| brand == compat) {
            return true;
        }
        offset += 4;
    }
    false
}

fn scan_meta_box(file: &[u8], body: &[u8], identifier: &mut Option<String>, description: &mut Option<String>) {
    let mut item_kinds: HashMap<u32, [u8; 4]> = HashMap::new();
    let mut item_ranges: HashMap<u32, (u8, Vec<(usize, usize)>)> = HashMap::new();
    let mut idat_payload: &[u8] = &[];
    let mut cursor = 0usize;
    while let Some(child) = next_box(body, &mut cursor) {
        match &child.kind {
            b"iinf" => parse_iinf(child.payload, &mut item_kinds),
            b"iloc" => parse_iloc(child.payload, &mut item_ranges),
            b"idat" => idat_payload = child.payload,
            b"xml " if child.payload.len() > 4 => parse_xmp_metadata(&child.payload[4..], identifier, description),
            b"uuid" if child.payload.starts_with(&XMP_UUID) => {
                parse_xmp_metadata(&child.payload[16..], identifier, description)
            }
            _ => {}
        }
    }
    for (item_id, kind) in item_kinds {
        if &kind != b"Exif" && &kind != b"mime" {
            continue;
        }
        let Some((method, extents)) = item_ranges.get(&item_id) else {
            continue;
        };
        let source = if *method == 1 { idat_payload } else { file };
        let mut combined = Vec::new();
        for &(offset, length) in extents {
            let Some(end) = offset.checked_add(length) else {
                continue;
            };
            if end <= source.len() {
                combined.extend_from_slice(&source[offset..end]);
            }
        }
        if &kind == b"Exif" {
            parse_exif_item(&combined, identifier, description);
        } else {
            parse_xmp_metadata(&combined, identifier, description);
        }
    }
}

fn parse_iinf(payload: &[u8], out: &mut HashMap<u32, [u8; 4]>) {
    if payload.len() < 6 {
        return;
    }
    let version = payload[0];
    let mut cursor = if version == 0 { 6 } else { 8 };
    while let Some(infe) = next_box(payload, &mut cursor) {
        if &infe.kind != b"infe" || infe.payload.len() < 12 {
            continue;
        }
        let infe_version = infe.payload[0];
        if infe_version == 2 && infe.payload.len() >= 12 {
            let item_id = u32::from(u16::from_be_bytes([infe.payload[4], infe.payload[5]]));
            let item_type = [infe.payload[8], infe.payload[9], infe.payload[10], infe.payload[11]];
            out.insert(item_id, item_type);
        } else if infe_version >= 3 && infe.payload.len() >= 14 {
            let item_id = u32::from_be_bytes([infe.payload[4], infe.payload[5], infe.payload[6], infe.payload[7]]);
            let item_type = [infe.payload[10], infe.payload[11], infe.payload[12], infe.payload[13]];
            out.insert(item_id, item_type);
        }
    }
}

fn read_be_uint(bytes: &[u8], cursor: &mut usize, size: usize) -> Option<usize> {
    if size == 0 {
        return Some(0);
    }
    if *cursor + size > bytes.len() || size > 8 {
        return None;
    }
    let mut value = 0usize;
    for &byte in &bytes[*cursor..*cursor + size] {
        value = (value << 8) | usize::from(byte);
    }
    *cursor += size;
    Some(value)
}

fn parse_iloc(payload: &[u8], out: &mut HashMap<u32, (u8, Vec<(usize, usize)>)>) {
    if payload.len() < 8 {
        return;
    }
    let (version, offset_size, length_size) =
        (payload[0], usize::from(payload[4] >> 4), usize::from(payload[4] & 0x0F));
    let base_offset_size = usize::from(payload[5] >> 4);
    let index_size = if version == 1 || version == 2 {
        usize::from(payload[5] & 0x0F)
    } else {
        0
    };
    let id_size = if version < 2 { 2 } else { 4 };
    let mut cursor = 6usize;
    let item_count = read_be_uint(payload, &mut cursor, id_size).unwrap_or(0);
    for _ in 0..item_count {
        let Some(item_id) = read_be_uint(payload, &mut cursor, id_size) else {
            break;
        };
        let method = if version == 1 || version == 2 {
            let Some(word) = read_be_uint(payload, &mut cursor, 2) else {
                break;
            };
            (word & 0x0F) as u8
        } else {
            0
        };
        if read_be_uint(payload, &mut cursor, 2).is_none() {
            break;
        }
        let (Some(base_offset), Some(extent_count)) = (
            read_be_uint(payload, &mut cursor, base_offset_size),
            read_be_uint(payload, &mut cursor, 2),
        ) else {
            break;
        };
        let mut extents = Vec::with_capacity(extent_count);
        for _ in 0..extent_count {
            if index_size > 0 && read_be_uint(payload, &mut cursor, index_size).is_none() {
                break;
            }
            let (Some(extent_offset), Some(extent_length)) = (
                read_be_uint(payload, &mut cursor, offset_size),
                read_be_uint(payload, &mut cursor, length_size),
            ) else {
                break;
            };
            extents.push((base_offset.saturating_add(extent_offset), extent_length));
        }
        out.insert(item_id as u32, (method, extents));
    }
}

fn parse_exif_item(bytes: &[u8], identifier: &mut Option<String>, description: &mut Option<String>) {
    if bytes.len() < 12 {
        return;
    }
    let tiff_offset = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let body = bytes.get(4..).unwrap_or(&[]);
    let tiff = if tiff_offset < body.len() {
        &body[tiff_offset..]
    } else if body.starts_with(b"Exif\0\0") {
        &body[6..]
    } else {
        body
    };
    if tiff.len() < 8 {
        return;
    }
    let little_endian = match &tiff[0..2] {
        b"II" => true,
        b"MM" => false,
        _ => return,
    };
    let read_u16 = |slice: &[u8], at: usize| -> Option<u16> {
        let pair: [u8; 2] = slice.get(at..at + 2)?.try_into().ok()?;
        Some(if little_endian {
            u16::from_le_bytes(pair)
        } else {
            u16::from_be_bytes(pair)
        })
    };
    let read_u32 = |slice: &[u8], at: usize| -> Option<u32> {
        let quad: [u8; 4] = slice.get(at..at + 4)?.try_into().ok()?;
        Some(if little_endian {
            u32::from_le_bytes(quad)
        } else {
            u32::from_be_bytes(quad)
        })
    };
    if read_u16(tiff, 2) != Some(42) {
        return;
    }
    let Some(ifd0_offset) = read_u32(tiff, 4) else {
        return;
    };
    let mut exif_sub_ifd = None;
    scan_tiff_ifd(tiff, ifd0_offset as usize, &read_u16, &read_u32, |tag, value, raw| {
        if tag == TAG_IMAGE_DESCRIPTION && description.is_none() {
            *description = value;
        } else if tag == TAG_EXIF_IFD_POINTER {
            exif_sub_ifd = Some(raw as usize);
        }
    });
    if let Some(sub_offset) = exif_sub_ifd {
        scan_tiff_ifd(tiff, sub_offset, &read_u16, &read_u32, |tag, value, _| {
            if tag == TAG_IMAGE_UNIQUE_ID && identifier.is_none() {
                *identifier = value;
            }
        });
    }
}

fn scan_tiff_ifd(
    tiff: &[u8],
    offset: usize,
    read_u16: &dyn Fn(&[u8], usize) -> Option<u16>,
    read_u32: &dyn Fn(&[u8], usize) -> Option<u32>,
    mut on_entry: impl FnMut(u16, Option<String>, u32),
) {
    let Some(count) = read_u16(tiff, offset) else {
        return;
    };
    for index in 0..usize::from(count) {
        let entry = offset + 2 + index * 12;
        let (Some(tag), Some(field_type), Some(value_count), Some(value_raw)) = (
            read_u16(tiff, entry),
            read_u16(tiff, entry + 2),
            read_u32(tiff, entry + 4),
            read_u32(tiff, entry + 8),
        ) else {
            break;
        };
        let text = if field_type == 2 && value_count > 0 {
            let slice = if value_count <= 4 {
                tiff.get(entry + 8..entry + 8 + value_count as usize)
            } else {
                tiff.get(value_raw as usize..value_raw as usize + value_count as usize)
            };
            slice.map(|raw_text| {
                let trimmed = raw_text.split(|&byte| byte == 0).next().unwrap_or(raw_text);
                String::from_utf8_lossy(trimmed).into_owned()
            })
        } else {
            None
        };
        on_entry(tag, text, value_raw);
    }
}

fn parse_xmp_metadata(bytes: &[u8], identifier: &mut Option<String>, description: &mut Option<String>) {
    let text = String::from_utf8_lossy(bytes);
    if identifier.is_none() {
        *identifier =
            extract_xml_value(&text, "exif:ImageUniqueID").or_else(|| extract_xml_value(&text, "xmp:Identifier"));
    }
    if description.is_none() {
        *description = extract_xml_description(&text).or_else(|| extract_xml_value(&text, "tiff:ImageDescription"));
    }
}

fn extract_xml_value(xml: &str, name: &str) -> Option<String> {
    let attribute_prefix = format!("{name}=\"");
    if let Some(start) = xml.find(&attribute_prefix) {
        let rest = &xml[start + attribute_prefix.len()..];
        if let Some(end) = rest.find('"') {
            let value = rest[..end].trim();
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    let open = format!("<{name}");
    let close = format!("</{name}>");
    if let Some(tag_start) = xml.find(&open) {
        let after = &xml[tag_start + open.len()..];
        if let Some(gt) = after.find('>') {
            let inner = &after[gt + 1..];
            if let Some(end) = inner.find(&close) {
                let value = inner[..end].trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn extract_xml_description(xml: &str) -> Option<String> {
    let start = xml.find("<dc:description")?;
    let end = start + xml[start..].find("</dc:description>")?;
    let section = &xml[start..end];
    let li_start = section.find("<rdf:li")?;
    let after = &section[li_start..];
    let content_start = after.find('>')? + 1;
    let content_end = after[content_start..].find("</rdf:li>")?;
    let value = after[content_start..content_start + content_end].trim();
    (!value.is_empty()).then(|| value.to_string())
}
