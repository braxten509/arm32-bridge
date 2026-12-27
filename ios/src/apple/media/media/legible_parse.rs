//! Bounded WebVTT, HLS subtitle playlist, and MP4 `tx3g`/`wvtt` subtitle cue parsing.
//!
//! Used by `super::legible_output` to extract timed UTF-8 subtitle cues from local `.vtt` files,
//! HLS subtitle renditions, and MP4/MOV subtitle tracks with strict size and cue-count caps.
//!
//! Uses only standard-library file I/O.
//!
//! Main parts, in order: size limits and `SubtitleCue`, WebVTT/HLS playlist loaders, WebVTT
//! parser, and MP4 `tx3g`/`wvtt` sample-table parser.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const BOX_HEADER_SIZE: usize = 8;
const EXTENDED_BOX_HEADER_SIZE: usize = 16;
const MAX_SAMPLE_BYTES: usize = 1 << 20;
const MAX_MOOV_BYTES: u64 = 64 * 1024 * 1024;
const MAX_TEXT_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PLAYLIST_SEGMENTS: usize = 256;
const MAX_TOTAL_CUES: usize = 100_000;

/// One parsed subtitle cue with start/end times in seconds and plain UTF-8 text.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SubtitleCue {
    pub(super) start_seconds: f64,
    pub(super) end_seconds: f64,
    pub(super) text: String,
}

/// Reads up to `MAX_TEXT_FILE_BYTES` of a UTF-8 text file.
pub(super) fn read_bounded_text(path: &str) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_TEXT_FILE_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_TEXT_FILE_BYTES {
        bytes.truncate(MAX_TEXT_FILE_BYTES as usize);
    }
    String::from_utf8(bytes).ok()
}

/// Loads cues from a direct WebVTT file or an HLS subtitle segment playlist.
pub(super) fn load_vtt_or_subtitle_playlist(resolved: &str) -> Vec<SubtitleCue> {
    let Some(text) = read_bounded_text(resolved) else {
        return Vec::new();
    };
    if text.trim_start().starts_with("WEBVTT") {
        return parse_webvtt(&text);
    }
    let mut combined = Vec::new();
    let subtitle_parent = std::path::Path::new(resolved)
        .parent()
        .map(|folder| folder.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut segments_read = 0usize;
    for segment_line in text.lines().map(str::trim) {
        if segment_line.is_empty() || segment_line.starts_with('#') {
            continue;
        }
        if segments_read >= MAX_PLAYLIST_SEGMENTS || combined.len() >= MAX_TOTAL_CUES {
            break;
        }
        segments_read += 1;
        let segment_path = if segment_line.starts_with('/') || subtitle_parent.is_empty() {
            segment_line.to_string()
        } else {
            format!("{subtitle_parent}/{segment_line}")
        };
        if let Some(vtt_text) = read_bounded_text(&segment_path) {
            let remaining = MAX_TOTAL_CUES.saturating_sub(combined.len());
            combined.extend(parse_webvtt(&vtt_text).into_iter().take(remaining));
        }
    }
    combined
}

/// Loads cues from the first subtitle rendition referenced in an HLS multivariant playlist.
pub(super) fn load_hls_webvtt_cues(playlist_path: &str) -> Vec<SubtitleCue> {
    let Some(contents) = read_bounded_text(playlist_path) else {
        return Vec::new();
    };
    let parent = std::path::Path::new(playlist_path)
        .parent()
        .map(|folder| folder.to_string_lossy().to_string())
        .unwrap_or_default();
    for line in contents.lines().map(str::trim) {
        if !line.starts_with("#EXT-X-MEDIA:") || !line.contains("TYPE=SUBTITLES") {
            continue;
        }
        let Some(uri_offset) = line.find("URI=\"") else {
            continue;
        };
        let rest = &line[uri_offset + 5..];
        let Some(end_quote) = rest.find('"') else {
            continue;
        };
        let uri = &rest[..end_quote];
        let resolved = if uri.starts_with('/') || parent.is_empty() {
            uri.to_string()
        } else {
            format!("{parent}/{uri}")
        };
        let loaded = load_vtt_or_subtitle_playlist(&resolved);
        if !loaded.is_empty() {
            return loaded;
        }
    }
    Vec::new()
}

/// Parses WebVTT cues (`HH:MM:SS.mmm --> HH:MM:SS.mmm` or `MM:SS.mmm --> MM:SS.mmm`).
pub(super) fn parse_webvtt(input: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let lines: Vec<&str> = input.lines().collect();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index].trim();
        let Some((start_part, rest)) = line.split_once("-->") else {
            index += 1;
            continue;
        };
        let end_part = rest.split_whitespace().next().unwrap_or("");
        let (Some(start_seconds), Some(end_seconds)) = (parse_vtt_timestamp(start_part), parse_vtt_timestamp(end_part))
        else {
            index += 1;
            continue;
        };
        index += 1;
        let mut cue_lines = Vec::new();
        while index < lines.len() && !lines[index].trim().is_empty() {
            cue_lines.push(strip_vtt_tags(lines[index].trim()));
            index += 1;
        }
        let text = cue_lines.join("\n");
        if !text.is_empty() && end_seconds >= start_seconds {
            cues.push(SubtitleCue {
                start_seconds,
                end_seconds,
                text,
            });
            if cues.len() >= MAX_TOTAL_CUES {
                break;
            }
        }
    }
    cues
}

/// Parses timed text cues from the selected (or first) `tx3g`/`wvtt` track in an MP4/MOV file.
pub(super) fn parse_mp4_subtitle_cues(path: &str, wanted_track_id: Option<i32>) -> Option<Vec<SubtitleCue>> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let moov = read_top_box(&mut file, length, b"moov")?;
    for (kind, trak) in iter_boxes(&moov) {
        if &kind != b"trak" {
            continue;
        }
        if let Some(wanted) = wanted_track_id {
            let track_id = find_child(trak, b"tkhd")
                .and_then(|tkhd| {
                    if tkhd.first() == Some(&1) {
                        read_be_u32(tkhd, 20)
                    } else {
                        read_be_u32(tkhd, 12)
                    }
                })
                .unwrap_or(0) as i32;
            if track_id != wanted {
                continue;
            }
        }
        let Some(mdia) = find_child(trak, b"mdia") else {
            continue;
        };
        let handler = find_child(mdia, b"hdlr").and_then(|data| data.get(8..12));
        if !matches!(handler, Some(b"text") | Some(b"sbtl")) {
            continue;
        }
        let timescale = find_child(mdia, b"mdhd")
            .and_then(|mdhd| {
                if mdhd.first() == Some(&1) {
                    read_be_u32(mdhd, 20)
                } else {
                    read_be_u32(mdhd, 12)
                }
            })
            .unwrap_or(1000)
            .max(1);
        let Some(stbl) = find_child(mdia, b"minf").and_then(|minf| find_child(minf, b"stbl")) else {
            continue;
        };
        let codec = find_child(stbl, b"stsd")
            .and_then(|stsd| stsd.get(12..16))
            .unwrap_or(b"tx3g");
        let is_wvtt = codec == b"wvtt";
        let sizes = parse_stsz(find_child(stbl, b"stsz")?);
        let durations = parse_stts(find_child(stbl, b"stts")?, sizes.len());
        let chunk_offsets = parse_chunk_offsets(stbl)?;
        let stsc = parse_stsc(find_child(stbl, b"stsc")?);
        let sample_locations = compute_sample_offsets(&sizes, &chunk_offsets, &stsc);
        let mut cues = Vec::new();
        let mut current_ticks = 0u64;
        for (index, (offset, size)) in sample_locations.into_iter().enumerate() {
            if cues.len() >= MAX_TOTAL_CUES {
                break;
            }
            let delta = durations.get(index).copied().unwrap_or(0);
            let start_seconds = current_ticks as f64 / f64::from(timescale);
            let end_seconds = (current_ticks + u64::from(delta)) as f64 / f64::from(timescale);
            current_ticks = current_ticks.saturating_add(u64::from(delta));
            if size == 0 || size > MAX_SAMPLE_BYTES {
                continue;
            }
            let mut buffer = vec![0u8; size];
            if file.seek(SeekFrom::Start(offset)).is_err() || file.read_exact(&mut buffer).is_err() {
                continue;
            }
            let text = if is_wvtt {
                decode_wvtt_sample(&buffer)
            } else {
                decode_tx3g_sample(&buffer)
            };
            if let Some(cue_text) = text {
                if !cue_text.is_empty() {
                    cues.push(SubtitleCue {
                        start_seconds,
                        end_seconds,
                        text: cue_text,
                    });
                }
            }
        }
        return Some(cues);
    }
    None
}

fn parse_vtt_timestamp(text: &str) -> Option<f64> {
    let cleaned = text.trim().replace(',', ".");
    let parts: Vec<&str> = cleaned.split(':').collect();
    match parts.as_slice() {
        [minutes, seconds] => {
            let minute_value = minutes.parse::<f64>().ok()?;
            let second_value = seconds.parse::<f64>().ok()?;
            Some(minute_value * 60.0 + second_value)
        }
        [hours, minutes, seconds] => {
            let hour_value = hours.parse::<f64>().ok()?;
            let minute_value = minutes.parse::<f64>().ok()?;
            let second_value = seconds.parse::<f64>().ok()?;
            Some(hour_value * 3600.0 + minute_value * 60.0 + second_value)
        }
        _ => None,
    }
}

fn strip_vtt_tags(line: &str) -> String {
    let mut output = String::with_capacity(line.len());
    let mut inside_tag = false;
    for character in line.chars() {
        match character {
            '<' => inside_tag = true,
            '>' => inside_tag = false,
            _ if !inside_tag => output.push(character),
            _ => {}
        }
    }
    output
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
}

fn decode_tx3g_sample(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 2 {
        return None;
    }
    let text_length = u16::from_be_bytes([bytes[0], bytes[1]]) as usize;
    let slice = bytes.get(2..2 + text_length.min(bytes.len() - 2))?;
    let text = String::from_utf8_lossy(slice).trim_end_matches('\0').to_string();
    (!text.is_empty()).then_some(text)
}

fn decode_wvtt_sample(bytes: &[u8]) -> Option<String> {
    let mut parts = Vec::new();
    for (kind, payload) in iter_boxes(bytes) {
        if &kind == b"vttc" {
            if let Some(payl) = find_child(payload, b"payl") {
                let text = strip_vtt_tags(&String::from_utf8_lossy(payl));
                if !text.is_empty() {
                    parts.push(text);
                }
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

fn read_top_box(file: &mut File, length: u64, wanted: &[u8; 4]) -> Option<Vec<u8>> {
    let mut offset = 0u64;
    while offset + BOX_HEADER_SIZE as u64 <= length {
        let mut header = [0u8; EXTENDED_BOX_HEADER_SIZE];
        file.seek(SeekFrom::Start(offset)).ok()?;
        let read_bytes = file.read(&mut header).ok()?;
        if read_bytes < BOX_HEADER_SIZE {
            break;
        }
        let mut size = u32::from_be_bytes(header[..4].try_into().ok()?) as u64;
        let mut skip = BOX_HEADER_SIZE as u64;
        if size == 1 && read_bytes >= EXTENDED_BOX_HEADER_SIZE {
            size = u64::from_be_bytes(header[8..16].try_into().ok()?);
            skip = EXTENDED_BOX_HEADER_SIZE as u64;
        } else if size == 0 {
            size = length - offset;
        }
        if size < skip || size > length - offset {
            break;
        }
        if &header[4..8] == wanted {
            let payload_length = size - skip;
            if payload_length > MAX_MOOV_BYTES {
                return None;
            }
            let mut body = vec![0u8; payload_length as usize];
            file.seek(SeekFrom::Start(offset + skip)).ok()?;
            file.read_exact(&mut body).ok()?;
            return Some(body);
        }
        offset += size;
    }
    None
}

fn iter_boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut list = Vec::new();
    let mut offset = 0usize;
    while offset + BOX_HEADER_SIZE <= bytes.len() {
        let mut size = read_be_u32(bytes, offset).unwrap_or(0) as u64;
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap();
        let mut skip = BOX_HEADER_SIZE;
        if size == 1 && offset + EXTENDED_BOX_HEADER_SIZE <= bytes.len() {
            size = u64::from_be_bytes(bytes[offset + 8..offset + 16].try_into().unwrap());
            skip = EXTENDED_BOX_HEADER_SIZE;
        } else if size == 0 {
            size = (bytes.len() - offset) as u64;
        }
        if size < skip as u64 || size > (bytes.len() - offset) as u64 {
            break;
        }
        list.push((kind, &bytes[offset + skip..offset + size as usize]));
        offset += size as usize;
    }
    list
}

fn find_child<'a>(bytes: &'a [u8], wanted: &[u8; 4]) -> Option<&'a [u8]> {
    iter_boxes(bytes)
        .into_iter()
        .find(|(kind, _)| kind == wanted)
        .map(|(_, payload)| payload)
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn parse_stts(stts: &[u8], max_samples: usize) -> Vec<u32> {
    let limit = max_samples.min(MAX_TOTAL_CUES);
    let count = (read_be_u32(stts, 4).unwrap_or(0) as usize).min(stts.len().saturating_sub(8) / 8);
    let mut durations = Vec::with_capacity(limit.min(4096));
    for i in 0..count {
        if durations.len() >= limit {
            break;
        }
        let sample_count = read_be_u32(stts, 8 + i * 8).unwrap_or(0) as usize;
        let delta = read_be_u32(stts, 12 + i * 8).unwrap_or(0);
        let remaining = limit - durations.len();
        durations.extend(std::iter::repeat_n(delta, sample_count.min(remaining)));
    }
    durations
}

fn parse_stsz(stsz: &[u8]) -> Vec<usize> {
    let fixed = read_be_u32(stsz, 4).unwrap_or(0) as usize;
    let count = (read_be_u32(stsz, 8).unwrap_or(0) as usize).min(MAX_TOTAL_CUES);
    if fixed > 0 {
        return vec![fixed; count];
    }
    let available = stsz.len().saturating_sub(12) / 4;
    (0..count.min(available))
        .map(|i| read_be_u32(stsz, 12 + i * 4).unwrap_or(0) as usize)
        .collect()
}

fn parse_chunk_offsets(stbl: &[u8]) -> Option<Vec<u64>> {
    if let Some(co64) = find_child(stbl, b"co64") {
        let count = (read_be_u32(co64, 4).unwrap_or(0) as usize).min(co64.len().saturating_sub(8) / 8);
        return Some(
            (0..count)
                .filter_map(|i| Some(u64::from_be_bytes(co64.get(8 + i * 8..16 + i * 8)?.try_into().ok()?)))
                .collect(),
        );
    }
    let stco = find_child(stbl, b"stco")?;
    let count = (read_be_u32(stco, 4).unwrap_or(0) as usize).min(stco.len().saturating_sub(8) / 4);
    Some(
        (0..count)
            .filter_map(|i| read_be_u32(stco, 8 + i * 4).map(u64::from))
            .collect(),
    )
}

fn parse_stsc(stsc: &[u8]) -> Vec<(usize, usize)> {
    let count = (read_be_u32(stsc, 4).unwrap_or(0) as usize).min(stsc.len().saturating_sub(8) / 12);
    (0..count)
        .map(|i| {
            (
                read_be_u32(stsc, 8 + i * 12).unwrap_or(1).max(1) as usize,
                read_be_u32(stsc, 12 + i * 12).unwrap_or(1) as usize,
            )
        })
        .collect()
}

fn compute_sample_offsets(sizes: &[usize], chunks: &[u64], stsc: &[(usize, usize)]) -> Vec<(u64, usize)> {
    let mut locations = Vec::with_capacity(sizes.len());
    let mut sample_index = 0usize;
    for (chunk_zero, &chunk_offset) in chunks.iter().enumerate() {
        let chunk_number = chunk_zero + 1;
        let per_chunk = stsc
            .iter()
            .rev()
            .find(|&&(first_chunk, _)| first_chunk <= chunk_number)
            .map_or(1, |&(_, count)| count);
        let mut cursor = chunk_offset;
        for _ in 0..per_chunk {
            let Some(&size) = sizes.get(sample_index) else {
                return locations;
            };
            locations.push((cursor, size));
            cursor = cursor.saturating_add(size as u64);
            sample_index += 1;
        }
    }
    locations
}
