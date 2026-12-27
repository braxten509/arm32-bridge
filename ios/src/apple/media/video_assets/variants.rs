//! `AVAssetVariant`, its video/audio attribute descriptors, `AVAssetVariantQualifier`, and HLS parsing.
//!
//! Used by `super::{media_selection, mod}` to parse RFC 8216 HLS multivariant playlists (`.m3u8`)
//! into real `AVAssetVariant` instances on `AVURLAsset -variants`.
//!
//! Uses `super::{media_selection, tracks}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry::Size`, and `crate::apple::shared`.
//!
//! Main parts, in order: HLS playlist data structs, `register`, RFC 8216 multivariant and media
//! rendition parsers, and Objective-C handlers for variants, attributes, and qualifiers.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::sync::Arc;

use super::super::media::{asset_summary, remote_url_of_asset, resolve_url};
use super::media_selection::option_identity;
use super::tracks::asset_path;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const VIDEO_RANGE_SDR: &str = "AVVideoRangeSDR";
const VIDEO_RANGE_PQ: &str = "AVVideoRangePQ";
const VIDEO_RANGE_HLG: &str = "AVVideoRangeHLG";
const FOURCC_AAC: u32 = u32::from_be_bytes(*b"aac ");
const FOURCC_AC3: u32 = u32::from_be_bytes(*b"ac-3");
const FOURCC_EC3: u32 = u32::from_be_bytes(*b"ec-3");
const FOURCC_ALAC: u32 = u32::from_be_bytes(*b"alac");
const FOURCC_FLAC: u32 = u32::from_be_bytes(*b"flac");
const FOURCC_OPUS: u32 = u32::from_be_bytes(*b"opus");
const FOURCC_AVC1: u32 = u32::from_be_bytes(*b"avc1");
const FOURCC_HVC1: u32 = u32::from_be_bytes(*b"hvc1");
const FOURCC_HEV1: u32 = u32::from_be_bytes(*b"hev1");
const FOURCC_DVH1: u32 = u32::from_be_bytes(*b"dvh1");
const FOURCC_AV01: u32 = u32::from_be_bytes(*b"av01");
const MAX_PLAYLIST_BYTES: u64 = 4 * 1024 * 1024;

/// One parsed `#EXT-X-MEDIA` rendition from an HLS multivariant playlist.
#[derive(Clone, Debug)]
pub(super) struct HlsRendition {
    pub(super) kind: String,
    pub(super) group_id: String,
    pub(super) name: String,
    pub(super) language: Option<String>,
    pub(super) channels: Option<String>,
    pub(super) uri: Option<String>,
    pub(super) is_default: bool,
}

struct VariantState {
    peak_bit_rate: f64,
    average_bit_rate: f64,
    video_attributes: Id,
    audio_attributes: Id,
    url: Id,
}

impl Drop for VariantState {
    fn drop(&mut self) {
        counted::release(self.video_attributes);
        counted::release(self.audio_attributes);
        counted::release(self.url);
    }
}

struct VideoAttributesState {
    video_range: String,
    codec_types: Vec<u32>,
    presentation_size: Size,
    nominal_frame_rate: f64,
    layout_attributes: Vec<Id>,
}

impl Drop for VideoAttributesState {
    fn drop(&mut self) {
        for item in self.layout_attributes.drain(..) {
            counted::release(item);
        }
    }
}

struct VideoLayoutState {
    stereo_components: u64,
    projection_type: u32,
}

struct AudioAttributesState {
    format_ids: Vec<u32>,
    renditions: Arc<Vec<HlsRendition>>,
}

struct RenditionAttributesState {
    channel_count: isize,
    binaural: bool,
    downmix: bool,
    immersive: bool,
}

static VARIANTS: Kind<VariantState> = Kind::new("AVAssetVariant");
static VIDEO_ATTRIBUTES: Kind<VideoAttributesState> = Kind::new("AVAssetVariantVideoAttributes");
static VIDEO_LAYOUTS: Kind<VideoLayoutState> = Kind::new("AVAssetVariantVideoLayoutAttributes");
static AUDIO_ATTRIBUTES: Kind<AudioAttributesState> = Kind::new("AVAssetVariantAudioAttributes");
static RENDITION_ATTRIBUTES: Kind<RenditionAttributesState> =
    Kind::new("AVAssetVariantAudioRenditionSpecificAttributes");

/// Registers `AVAssetVariant`, its attribute classes, `AVAssetVariantQualifier`, and `AVURLAsset -variants`.
pub(super) fn register() {
    VARIANTS.define();
    methods(
        VARIANTS.class(),
        &[
            ("peakBitRate", variant_peak_rate as usize),
            ("averageBitRate", variant_average_rate as usize),
            ("videoAttributes", variant_video_attributes as usize),
            ("audioAttributes", variant_audio_attributes as usize),
            ("URL", variant_url as usize),
        ],
    );

    VIDEO_ATTRIBUTES.define();
    methods(
        VIDEO_ATTRIBUTES.class(),
        &[
            ("videoRange", video_range as usize),
            ("codecTypes", video_codec_types as usize),
            ("presentationSize", video_presentation_size as usize),
            ("nominalFrameRate", video_frame_rate as usize),
            ("videoLayoutAttributes", video_layout_attributes as usize),
        ],
    );

    VIDEO_LAYOUTS.define();
    methods(
        VIDEO_LAYOUTS.class(),
        &[
            ("stereoViewComponents", layout_stereo_components as usize),
            ("projectionType", layout_projection_type as usize),
        ],
    );

    AUDIO_ATTRIBUTES.define();
    methods(
        AUDIO_ATTRIBUTES.class(),
        &[
            ("formatIDs", audio_format_ids as usize),
            (
                "renditionSpecificAttributesForMediaOption:",
                audio_rendition_for_option as usize,
            ),
        ],
    );

    RENDITION_ATTRIBUTES.define();
    methods(
        RENDITION_ATTRIBUTES.class(),
        &[
            ("channelCount", rendition_channel_count as usize),
            ("isBinaural", rendition_is_binaural as usize),
            ("isDownmix", rendition_is_downmix as usize),
            ("isImmersive", rendition_is_immersive as usize),
        ],
    );

    super::variant_qualifiers::register();

    methods(
        runtime::class_named("AVURLAsset"),
        &[("variants", url_asset_variants as usize)],
    );
}

/// Reports whether `asset` is eligible for HLS `.m3u8` parsing (HTTP/HTTPS URL or `resourceLoader` delegate).
///
/// Apple's AVFoundation does not parse HLS playlists from plain local `file://` URLs.
pub(super) fn allows_hls_playlist(asset: Id) -> bool {
    if asset == 0 {
        return false;
    }
    if super::game_fed::is_game_fed(asset) {
        return true;
    }
    let loader = property_get(asset, "resourceLoader").unwrap_or(0) as Id;
    if loader != 0 && runtime::send(loader, "delegate", &[]) != 0 {
        return true;
    }
    let url = property_get(asset, "url").unwrap_or(0) as Id;
    if url == 0 {
        return false;
    }
    let scheme = string::get(runtime::send(url, "scheme", &[])).to_ascii_lowercase();
    matches!(scheme.as_str(), "http" | "https")
}

/// The playlist of an asset and the address its entries are read against.
fn playlist_of(asset: Id) -> Option<(String, String)> {
    if remote_url_of_asset(asset).is_some() {
        return asset_summary(asset)?.playlist.clone();
    }
    let path = asset_path(asset)?;
    let contents = read_bounded_playlist(&path)?;
    Some((path, contents))
}

/// Reads up to `MAX_PLAYLIST_BYTES` of a UTF-8 playlist file.
pub(super) fn read_bounded_playlist(path: &str) -> Option<String> {
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_PLAYLIST_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_PLAYLIST_BYTES {
        bytes.truncate(MAX_PLAYLIST_BYTES as usize);
    }
    String::from_utf8(bytes).ok()
}

fn parse_media_line(rest: &str) -> Option<HlsRendition> {
    let attributes = parse_attribute_list(rest);
    let kind = attribute_value(&attributes, "TYPE").unwrap_or_default();
    if kind.is_empty() {
        return None;
    }
    Some(HlsRendition {
        kind,
        group_id: attribute_value(&attributes, "GROUP-ID").unwrap_or_default(),
        name: attribute_value(&attributes, "NAME").unwrap_or_default(),
        language: attribute_value(&attributes, "LANGUAGE"),
        channels: attribute_value(&attributes, "CHANNELS"),
        uri: attribute_value(&attributes, "URI"),
        is_default: attribute_value(&attributes, "DEFAULT").is_some_and(|value| value.eq_ignore_ascii_case("YES")),
    })
}

/// Parses `#EXT-X-MEDIA` lines from an HLS multivariant playlist text.
pub(super) fn parse_hls_media_renditions(playlist: &str) -> Vec<HlsRendition> {
    playlist
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#EXT-X-MEDIA:"))
        .filter_map(parse_media_line)
        .collect()
}

struct ParsedStreamInf {
    peak_bit_rate: f64,
    average_bit_rate: f64,
    presentation_size: Size,
    nominal_frame_rate: f64,
    video_range: String,
    codec_types: Vec<u32>,
    format_ids: Vec<u32>,
    audio_group: Option<String>,
    uri: String,
}

/// Parses `#EXT-X-MEDIA` and `#EXT-X-STREAM-INF` entries in a single pass and shares rendition groups.
fn parse_hls_variants(playlist: &str, base_url_path: &str) -> Vec<Id> {
    let base_directory = std::path::Path::new(base_url_path)
        .parent()
        .map(|parent| parent.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut audio_by_group: HashMap<String, Vec<HlsRendition>> = HashMap::new();
    let mut all_audio: Vec<HlsRendition> = Vec::new();
    let mut streams: Vec<ParsedStreamInf> = Vec::new();
    let mut pending_stream: Option<ParsedStreamInf> = None;

    for raw_line in playlist.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            if let Some(rendition) = parse_media_line(rest) {
                if rendition.kind == "AUDIO" {
                    audio_by_group
                        .entry(rendition.group_id.clone())
                        .or_default()
                        .push(rendition.clone());
                    all_audio.push(rendition);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            if let Some(previous) = pending_stream.take() {
                streams.push(previous);
            }
            let attributes = parse_attribute_list(rest);
            let peak_bit_rate = attribute_value(&attributes, "BANDWIDTH")
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0);
            let average_bit_rate = attribute_value(&attributes, "AVERAGE-BANDWIDTH")
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0);
            let presentation_size = attribute_value(&attributes, "RESOLUTION")
                .and_then(|value| parse_resolution(&value))
                .unwrap_or_default();
            let nominal_frame_rate = attribute_value(&attributes, "FRAME-RATE")
                .and_then(|value| value.parse::<f64>().ok())
                .unwrap_or(0.0);
            let video_range = match attribute_value(&attributes, "VIDEO-RANGE").as_deref() {
                Some("PQ") => VIDEO_RANGE_PQ.to_string(),
                Some("HLG") => VIDEO_RANGE_HLG.to_string(),
                _ => VIDEO_RANGE_SDR.to_string(),
            };
            let (codec_types, format_ids) = attribute_value(&attributes, "CODECS")
                .map(|codecs| parse_codecs(&codecs))
                .unwrap_or_default();
            pending_stream = Some(ParsedStreamInf {
                peak_bit_rate,
                average_bit_rate,
                presentation_size,
                nominal_frame_rate,
                video_range,
                codec_types,
                format_ids,
                audio_group: attribute_value(&attributes, "AUDIO"),
                uri: String::new(),
            });
            continue;
        }
        if !line.starts_with('#') {
            if let Some(mut entry) = pending_stream.take() {
                entry.uri = line.to_string();
                streams.push(entry);
            }
        }
    }
    if let Some(last) = pending_stream.take() {
        streams.push(last);
    }

    let shared_all = Arc::new(all_audio);
    let shared_empty = Arc::new(Vec::new());
    let shared_groups: HashMap<String, Arc<Vec<HlsRendition>>> = audio_by_group
        .into_iter()
        .map(|(group, list)| (group, Arc::new(list)))
        .collect();

    let mut variants = Vec::with_capacity(streams.len());
    for entry in streams {
        let matching_renditions = match entry.audio_group.as_deref() {
            Some(group_id) => shared_groups
                .get(group_id)
                .cloned()
                .unwrap_or_else(|| Arc::clone(&shared_empty)),
            None => Arc::clone(&shared_all),
        };
        let layout_id = VIDEO_LAYOUTS.make(VideoLayoutState {
            stereo_components: 0,
            projection_type: u32::from_be_bytes(*b"rect"),
        });
        let video_attributes = if entry.presentation_size.width > 0.0 || !entry.codec_types.is_empty() {
            VIDEO_ATTRIBUTES.make(VideoAttributesState {
                video_range: entry.video_range,
                codec_types: entry.codec_types,
                presentation_size: entry.presentation_size,
                nominal_frame_rate: entry.nominal_frame_rate,
                layout_attributes: vec![layout_id],
            })
        } else {
            counted::release(layout_id);
            0
        };
        let audio_attributes = if !entry.format_ids.is_empty() || !matching_renditions.is_empty() {
            AUDIO_ATTRIBUTES.make(AudioAttributesState {
                format_ids: entry.format_ids,
                renditions: matching_renditions,
            })
        } else {
            0
        };
        let variant_url = if entry.uri.is_empty() {
            0
        } else if entry.uri.contains("://") || base_url_path.contains("://") {
            let address = if entry.uri.contains("://") {
                entry.uri
            } else {
                resolve_url(base_url_path, &entry.uri)
            };
            let text = counted::autorelease(string::make(&address));
            counted::retain(runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text]))
        } else {
            let full = if base_directory.is_empty() {
                entry.uri
            } else {
                format!("{base_directory}/{}", entry.uri)
            };
            let text = counted::autorelease(string::make(&full));
            counted::retain(runtime::send(
                runtime::class_named("NSURL"),
                "fileURLWithPath:",
                &[text],
            ))
        };
        variants.push(VARIANTS.make(VariantState {
            peak_bit_rate: entry.peak_bit_rate,
            average_bit_rate: entry.average_bit_rate,
            video_attributes,
            audio_attributes,
            url: variant_url,
        }));
    }
    variants
}

fn parse_attribute_list(input: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let bytes = input.as_bytes();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor] == b',' || bytes[cursor].is_ascii_whitespace()) {
            cursor += 1;
        }
        let key_start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'=' && bytes[cursor] != b',' {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            break;
        }
        let key = input[key_start..cursor].trim().to_string();
        cursor += 1;
        let value = if cursor < bytes.len() && bytes[cursor] == b'"' {
            cursor += 1;
            let value_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != b'"' {
                cursor += 1;
            }
            let text = input[value_start..cursor].to_string();
            if cursor < bytes.len() {
                cursor += 1;
            }
            text
        } else {
            let value_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != b',' {
                cursor += 1;
            }
            input[value_start..cursor].trim().to_string()
        };
        pairs.push((key, value));
    }
    pairs
}

fn attribute_value(pairs: &[(String, String)], key: &str) -> Option<String> {
    pairs
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value.clone())
}

fn parse_resolution(text: &str) -> Option<Size> {
    let (width_text, height_text) = text.split_once(['x', 'X'])?;
    Some(Size {
        width: width_text.parse::<f64>().ok()?,
        height: height_text.parse::<f64>().ok()?,
    })
}

fn parse_codecs(codecs_text: &str) -> (Vec<u32>, Vec<u32>) {
    let mut video = Vec::new();
    let mut audio = Vec::new();
    for entry in codecs_text.split(',').map(str::trim) {
        let lower = entry.to_ascii_lowercase();
        if lower.starts_with("avc1") || lower.starts_with("avc3") {
            video.push(FOURCC_AVC1);
        } else if lower.starts_with("hvc1") {
            video.push(FOURCC_HVC1);
        } else if lower.starts_with("hev1") {
            video.push(FOURCC_HEV1);
        } else if lower.starts_with("dvh1") || lower.starts_with("dvhe") {
            video.push(FOURCC_DVH1);
        } else if lower.starts_with("av01") {
            video.push(FOURCC_AV01);
        } else if lower.starts_with("mp4a") {
            audio.push(FOURCC_AAC);
        } else if lower.starts_with("ec-3") {
            audio.push(FOURCC_EC3);
        } else if lower.starts_with("ac-3") {
            audio.push(FOURCC_AC3);
        } else if lower.starts_with("alac") {
            audio.push(FOURCC_ALAC);
        } else if lower.starts_with("flac") {
            audio.push(FOURCC_FLAC);
        } else if lower.starts_with("opus") {
            audio.push(FOURCC_OPUS);
        }
    }
    (video, audio)
}

fn parse_channel_spec(channels: Option<&str>) -> (isize, bool, bool, bool) {
    let Some(spec) = channels else {
        return (2, false, false, false);
    };
    let mut parts = spec.split('/');
    let count = parts.next().and_then(|first| first.parse::<isize>().ok()).unwrap_or(2);
    let flags = parts.next().unwrap_or("").to_ascii_uppercase();
    let immersive = flags.contains("JOC") || count > 6;
    let binaural = flags.contains("BINAURAL");
    let downmix = flags.contains("DOWNMIX");
    (count, binaural, downmix, immersive)
}

extern "C" fn url_asset_variants(this: Id, _: Sel) -> Id {
    if let Some(cached) = property_get(this, "hlsVariants") {
        if cached != 0 {
            return cached as Id;
        }
    }
    if !allows_hls_playlist(this) {
        return collections::array_autoreleased(&[]);
    }
    let Some((path, contents)) = playlist_of(this) else {
        return collections::array_autoreleased(&[]);
    };
    if !contents.contains("#EXTM3U") {
        return collections::array_autoreleased(&[]);
    }
    let items = parse_hls_variants(&contents, &path);
    let array = collections::array_from(&items);
    property_set_object(this, "hlsVariants", array);
    counted::release(array);
    for item in items {
        counted::release(item);
    }
    property_get(this, "hlsVariants").unwrap_or(0) as Id
}

extern "C" fn variant_peak_rate(this: Id, _: Sel) -> f64 {
    VARIANTS.value(this).map_or(-1.0, |state| state.peak_bit_rate)
}

extern "C" fn variant_average_rate(this: Id, _: Sel) -> f64 {
    VARIANTS.value(this).map_or(-1.0, |state| state.average_bit_rate)
}

extern "C" fn variant_video_attributes(this: Id, _: Sel) -> Id {
    VARIANTS.value(this).map_or(0, |state| state.video_attributes)
}

extern "C" fn variant_audio_attributes(this: Id, _: Sel) -> Id {
    VARIANTS.value(this).map_or(0, |state| state.audio_attributes)
}

extern "C" fn variant_url(this: Id, _: Sel) -> Id {
    VARIANTS.value(this).map_or(0, |state| state.url)
}

extern "C" fn video_range(this: Id, _: Sel) -> Id {
    let text = VIDEO_ATTRIBUTES
        .value(this)
        .map(|state| state.video_range.as_str())
        .unwrap_or(VIDEO_RANGE_SDR);
    counted::autorelease(string::make(text))
}

extern "C" fn video_codec_types(this: Id, _: Sel) -> Id {
    let Some(state) = VIDEO_ATTRIBUTES.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items: Vec<Id> = state
        .codec_types
        .iter()
        .map(|&code| collections::number_int(i64::from(code)))
        .collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn video_presentation_size(this: Id, _: Sel) -> Size {
    VIDEO_ATTRIBUTES
        .value(this)
        .map_or_else(Size::default, |state| state.presentation_size)
}

extern "C" fn video_frame_rate(this: Id, _: Sel) -> f64 {
    VIDEO_ATTRIBUTES
        .value(this)
        .map_or(-1.0, |state| state.nominal_frame_rate)
}

extern "C" fn video_layout_attributes(this: Id, _: Sel) -> Id {
    VIDEO_ATTRIBUTES.value(this).map_or_else(
        || collections::array_autoreleased(&[]),
        |state| collections::array_autoreleased(&state.layout_attributes),
    )
}

extern "C" fn layout_stereo_components(this: Id, _: Sel) -> u64 {
    VIDEO_LAYOUTS.value(this).map_or(0, |state| state.stereo_components)
}

extern "C" fn layout_projection_type(this: Id, _: Sel) -> u32 {
    VIDEO_LAYOUTS.value(this).map_or(0, |state| state.projection_type)
}

extern "C" fn audio_format_ids(this: Id, _: Sel) -> Id {
    let Some(state) = AUDIO_ATTRIBUTES.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let items: Vec<Id> = state
        .format_ids
        .iter()
        .map(|&code| collections::number_int(i64::from(code)))
        .collect();
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn audio_rendition_for_option(this: Id, _: Sel, option: Id) -> Id {
    let Some(state) = AUDIO_ATTRIBUTES.value(this) else {
        return 0;
    };
    let identity = option_identity(option);
    let matched = state
        .renditions
        .iter()
        .find(|rendition| {
            identity.as_ref().is_some_and(|(group_id, language, name)| {
                (group_id.is_empty() || &rendition.group_id == group_id)
                    && (&rendition.name == name || (language.is_some() && &rendition.language == language))
            })
        })
        .or_else(|| state.renditions.first());
    let (channel_count, binaural, downmix, immersive) =
        parse_channel_spec(matched.and_then(|rendition| rendition.channels.as_deref()));
    counted::autorelease(RENDITION_ATTRIBUTES.make(RenditionAttributesState {
        channel_count,
        binaural,
        downmix,
        immersive,
    }))
}

extern "C" fn rendition_channel_count(this: Id, _: Sel) -> isize {
    RENDITION_ATTRIBUTES.value(this).map_or(-1, |state| state.channel_count)
}

extern "C" fn rendition_is_binaural(this: Id, _: Sel) -> bool {
    RENDITION_ATTRIBUTES.value(this).is_some_and(|state| state.binaural)
}

extern "C" fn rendition_is_downmix(this: Id, _: Sel) -> bool {
    RENDITION_ATTRIBUTES.value(this).is_some_and(|state| state.downmix)
}

extern "C" fn rendition_is_immersive(this: Id, _: Sel) -> bool {
    RENDITION_ATTRIBUTES.value(this).is_some_and(|state| state.immersive)
}
