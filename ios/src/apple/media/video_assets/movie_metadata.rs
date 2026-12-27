//! Container metadata extraction from MP4/MOV (`meta`/`keys`/`ilst`, `udta`) and ID3v2 tags.
//!
//! Used by `super::asset_metadata` to populate `AVAsset -metadata` and `commonMetadata` items and
//! map container keys to Apple `AVMetadataCommonKey*` names.
//!
//! Uses `super::movie_header::read_moov_from_path` and `super::tracks::boxes`.
//!
//! Main parts, in order: `ParsedMetadata`, public `read_file_metadata` and `common_key_for`, and
//! private MP4/QuickTime and ID3v2 parsers.

use std::fs::File;
use std::io::Read;

use super::movie_header::read_moov_from_path;
use super::tracks::boxes;

/// One extracted metadata entry from an MP4/MOV container or ID3 tag.
#[derive(Clone, Debug)]
pub(super) struct ParsedMetadata {
    pub(super) key_space: String,
    pub(super) key: String,
    pub(super) identifier: String,
    pub(super) common_key: Option<String>,
    pub(super) value_text: String,
    pub(super) language_tag: Option<String>,
}

/// Extracts metadata items from an MP4/MOV `moov` payload (`meta`/`keys`/`ilst` and `udta`).
pub(super) fn parse_moov_metadata(moov: &[u8]) -> Vec<ParsedMetadata> {
    let mut results = Vec::new();
    for (kind, payload) in boxes(moov) {
        if &kind == b"meta" {
            parse_meta_box(payload, &mut results);
        } else if &kind == b"udta" {
            parse_udta_box(payload, &mut results);
        }
    }
    results
}

/// Extracts metadata items from an MP4/MOV file or an ID3v2-tagged audio file at `path`.
pub(super) fn read_file_metadata(path: &str) -> Vec<ParsedMetadata> {
    if let Some(moov) = read_moov_from_path(path) {
        return parse_moov_metadata(&moov);
    }
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let mut header = [0u8; 10];
    if file.read_exact(&mut header).is_err() || &header[0..3] != b"ID3" {
        return Vec::new();
    }
    let version = header[3];
    let tag_size = ((u32::from(header[6] & 0x7F)) << 21)
        | ((u32::from(header[7] & 0x7F)) << 14)
        | ((u32::from(header[8] & 0x7F)) << 7)
        | u32::from(header[9] & 0x7F);
    let clamped = (tag_size as usize).min(4 << 20);
    let mut body = vec![0u8; clamped];
    if file.read_exact(&mut body).is_err() {
        return Vec::new();
    }
    parse_id3v2_frames(version, &body)
}

/// Maps a metadata `(key_space, key)` pair to its Apple `AVMetadataCommonKey*` equivalent, if known.
pub(super) fn common_key_for(key_space: &str, key: &str) -> Option<&'static str> {
    if key_space == "comn" {
        return Some(match key {
            "title" => "title",
            "creator" => "creator",
            "subject" => "subject",
            "description" => "description",
            "publisher" => "publisher",
            "contributor" => "contributor",
            "creationDate" => "creationDate",
            "lastModifiedDate" => "lastModifiedDate",
            "type" => "type",
            "format" => "format",
            "identifier" => "identifier",
            "source" => "source",
            "language" => "language",
            "relation" => "relation",
            "location" => "location",
            "copyrights" => "copyrights",
            "albumName" => "albumName",
            "author" => "author",
            "artist" => "artist",
            "artwork" => "artwork",
            "make" => "make",
            "model" => "model",
            "software" => "software",
            _ => return None,
        });
    }
    match key {
        "com.apple.quicktime.title" | "\u{00a9}nam" | "TIT2" => Some("title"),
        "com.apple.quicktime.artist" | "\u{00a9}ART" | "TPE1" => Some("artist"),
        "com.apple.quicktime.album" | "\u{00a9}alb" | "TALB" => Some("albumName"),
        "com.apple.quicktime.author" | "\u{00a9}aut" | "TCOM" => Some("author"),
        "com.apple.quicktime.copyright" | "cprt" | "TCOP" => Some("copyrights"),
        "com.apple.quicktime.creationdate" | "\u{00a9}day" | "TDRC" | "TYER" => Some("creationDate"),
        "com.apple.quicktime.description" | "desc" | "\u{00a9}cmt" | "COMM" => Some("description"),
        "com.apple.quicktime.software" | "\u{00a9}too" | "TSSE" => Some("software"),
        "com.apple.quicktime.make" | "\u{00a9}mak" => Some("make"),
        "com.apple.quicktime.model" | "\u{00a9}mod" => Some("model"),
        "com.apple.quicktime.location.ISO6709" | "\u{00a9}xyz" => Some("location"),
        "com.apple.quicktime.artwork" | "covr" | "APIC" => Some("artwork"),
        "com.apple.quicktime.publisher" | "TPUB" => Some("publisher"),
        "\u{00a9}lyr" | "USLT" => Some("lyrics"),
        _ => None,
    }
}

fn big_endian_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn big_endian_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn child_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, payload)| payload)
}

fn parse_meta_box(meta: &[u8], results: &mut Vec<ParsedMetadata>) {
    let children = if meta.len() >= 12 && (&meta[4..8] == b"hdlr" || &meta[4..8] == b"keys" || &meta[4..8] == b"ilst") {
        boxes(meta)
    } else if meta.len() >= 4 {
        boxes(&meta[4..])
    } else {
        return;
    };
    let mut keys: Vec<(String, String)> = Vec::new();
    let mut ilst_payload: Option<&[u8]> = None;
    for (kind, payload) in children {
        if &kind == b"keys" && payload.len() >= 8 {
            let count = big_endian_u32(payload, 4).unwrap_or(0) as usize;
            let mut offset = 8usize;
            for _ in 0..count {
                let Some(entry_size) = big_endian_u32(payload, offset).map(|value| value as usize) else {
                    break;
                };
                if entry_size < 8 || offset + entry_size > payload.len() {
                    break;
                }
                let namespace = String::from_utf8_lossy(&payload[offset + 4..offset + 8]).to_string();
                let name = String::from_utf8_lossy(&payload[offset + 8..offset + entry_size]).to_string();
                keys.push((namespace, name));
                offset += entry_size;
            }
        } else if &kind == b"ilst" {
            ilst_payload = Some(payload);
        }
    }
    let Some(ilst) = ilst_payload else {
        return;
    };
    for (item_kind, item_payload) in boxes(ilst) {
        let Some(data_box) = child_box(item_payload, b"data") else {
            continue;
        };
        if data_box.len() < 8 {
            continue;
        }
        let value_text = String::from_utf8_lossy(&data_box[8..]).to_string();
        let index = u32::from_be_bytes(item_kind);
        let (key_space, key) = if index >= 1 && (index as usize) <= keys.len() {
            let (space, name) = &keys[(index as usize) - 1];
            (space.clone(), name.clone())
        } else {
            let name = decode_fourcc_latin1(item_kind);
            ("itsk".to_string(), name)
        };
        let identifier = format!("{key_space}/{key}");
        let common_key = common_key_for(&key_space, &key).map(str::to_string);
        results.push(ParsedMetadata {
            key_space,
            key,
            identifier,
            common_key,
            value_text,
            language_tag: None,
        });
    }
}

fn parse_udta_box(udta: &[u8], results: &mut Vec<ParsedMetadata>) {
    for (kind, payload) in boxes(udta) {
        if &kind == b"meta" {
            parse_meta_box(payload, results);
        } else if kind[0] == 0xA9 && payload.len() >= 4 {
            let text_length = big_endian_u16(payload, 0).unwrap_or(0) as usize;
            let text_bytes = payload.get(4..4 + text_length.min(payload.len() - 4)).unwrap_or(&[]);
            let key = decode_fourcc_latin1(kind);
            let identifier = format!("udta/{key}");
            let common_key = common_key_for("udta", &key).map(str::to_string);
            results.push(ParsedMetadata {
                key_space: "udta".to_string(),
                key,
                identifier,
                common_key,
                value_text: String::from_utf8_lossy(text_bytes).to_string(),
                language_tag: None,
            });
        }
    }
}

fn decode_fourcc_latin1(bytes: [u8; 4]) -> String {
    bytes.iter().map(|&byte| char::from(byte)).collect()
}

fn parse_id3v2_frames(version: u8, body: &[u8]) -> Vec<ParsedMetadata> {
    let mut results = Vec::new();
    let mut cursor = 0usize;
    while cursor + 10 <= body.len() {
        let frame_id = &body[cursor..cursor + 4];
        if frame_id[0] == 0 {
            break;
        }
        let size = if version >= 4 {
            ((u32::from(body[cursor + 4] & 0x7F)) << 21)
                | ((u32::from(body[cursor + 5] & 0x7F)) << 14)
                | ((u32::from(body[cursor + 6] & 0x7F)) << 7)
                | u32::from(body[cursor + 7] & 0x7F)
        } else {
            u32::from_be_bytes([body[cursor + 4], body[cursor + 5], body[cursor + 6], body[cursor + 7]])
        } as usize;
        cursor += 10;
        if size == 0 || cursor + size > body.len() {
            break;
        }
        let payload = &body[cursor..cursor + size];
        cursor += size;
        if frame_id[0] == b'T' && payload.len() >= 2 {
            let key = String::from_utf8_lossy(frame_id).to_string();
            let text = decode_id3_text(payload[0], &payload[1..]);
            let common_key = common_key_for("org.id3", &key).map(str::to_string);
            let identifier = format!("org.id3/{key}");
            results.push(ParsedMetadata {
                key_space: "org.id3".to_string(),
                key,
                identifier,
                common_key,
                value_text: text,
                language_tag: None,
            });
        }
    }
    results
}

fn decode_id3_text(encoding: u8, bytes: &[u8]) -> String {
    match encoding {
        0 => bytes
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| char::from(byte))
            .collect(),
        3 => String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string(),
        1 | 2 => {
            let (little_endian, start) = if bytes.starts_with(&[0xFF, 0xFE]) {
                (true, 2)
            } else if bytes.starts_with(&[0xFE, 0xFF]) {
                (false, 2)
            } else {
                (false, 0)
            };
            let units: Vec<u16> = bytes[start..]
                .chunks_exact(2)
                .map(|pair| {
                    if little_endian {
                        u16::from_le_bytes([pair[0], pair[1]])
                    } else {
                        u16::from_be_bytes([pair[0], pair[1]])
                    }
                })
                .take_while(|&unit| unit != 0)
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).trim_end_matches('\0').to_string(),
    }
}
