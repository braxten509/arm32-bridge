//! Sound format descriptions: their cookie, speaker layout, list of formats and comparisons.
//!
//! Used by `super::register` and `super` (`forget`). Uses `crate::apple::media::core_video` and
//! `crate::apple::audio::audio_file::Asbd`.
//!
//! Main parts, in order: what is kept per description, `register`, making, the kept bytes, the
//! format list, comparing and summing up.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::apple::audio::audio_file::Asbd;
use crate::apple::core_data::collections;
use crate::apple::media::core_video::{make_audio_description_part, with_part_ref};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -12710;
/// The `CMAudioFormatDescriptionMask` bits.
const SAME_STREAM: u32 = 1;
const SAME_COOKIE: u32 = 2;
const SAME_LAYOUT: u32 = 4;
const SAME_EXTENSIONS: u32 = 8;

const MONO: u32 = (100 << 16) | 1;
const STEREO: u32 = (101 << 16) | 2;
const DISCRETE_IN_ORDER: u32 = 147 << 16;
const FORMAT_AAC_LC: u32 = u32::from_be_bytes(*b"aac ");
const FORMAT_AAC_HE: u32 = u32::from_be_bytes(*b"aach");
const FORMAT_AAC_HE_VERSION_TWO: u32 = u32::from_be_bytes(*b"aacp");
const AAC_SAMPLE_RATES: [f64; 13] = [
    96_000.0, 88_200.0, 64_000.0, 48_000.0, 44_100.0, 32_000.0, 24_000.0, 22_050.0, 16_000.0, 12_000.0, 11_025.0,
    8_000.0, 7_350.0,
];

/// `AudioFormatListItem`.
#[repr(C)]
#[derive(Clone, Copy)]
struct FormatItem {
    format: Asbd,
    layout_tag: u32,
}

#[derive(Default)]
struct Kept {
    cookie: Arc<Vec<u8>>,
    layout: Arc<Vec<u8>>,
    /// Filled when first asked for, and then never moved.
    items: Option<Arc<Vec<FormatItem>>>,
}

static KEPT: Mutex<Option<HashMap<Id, Kept>>> = Mutex::new(None);

fn kept() -> MutexGuard<'static, Option<HashMap<Id, Kept>>> {
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<Output>(description: Id, work: impl FnOnce(&mut Kept) -> Output) -> Output {
    let mut table = kept();
    work(table.get_or_insert_with(HashMap::new).entry(description).or_default())
}

pub(super) fn forget(object: Id) {
    if let Some(table) = kept().as_mut() {
        table.remove(&object);
    }
}

/// Returns a copy of the stored native-endian `AudioChannelLayout` bytes for `description`, if any.
pub(in crate::apple::media) fn channel_layout_bytes(description: Id) -> Vec<u8> {
    if description == 0 {
        return Vec::new();
    }
    kept()
        .as_ref()
        .and_then(|table| table.get(&description))
        .map(|entry| entry.layout.as_ref().clone())
        .unwrap_or_default()
}

/// Registers the sound description functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMAudioFormatDescriptionCreate", create as usize),
        ("CMAudioFormatDescriptionGetMagicCookie", cookie as usize),
        ("CMAudioFormatDescriptionGetChannelLayout", layout as usize),
        ("CMAudioFormatDescriptionGetFormatList", format_list as usize),
        ("CMAudioFormatDescriptionGetRichestDecodableFormat", richest as usize),
        (
            "CMAudioFormatDescriptionGetMostCompatibleFormat",
            most_compatible as usize,
        ),
        ("CMAudioFormatDescriptionEqual", equal as usize),
        ("CMAudioFormatDescriptionCreateSummary", summary as usize),
    ] {
        registry.function(name, function);
    }
}

fn format_of(description: Id) -> Option<Asbd> {
    with_part_ref(description, |part| part.format.as_ref().map(|format| **format)).flatten()
}

/// What a sound format description says, for those outside who build formats from it.
pub(crate) struct SoundDescription {
    pub format: Asbd,
    /// The bytes of its `AudioChannelLayout` and of its magic cookie; empty when it has none.
    pub layout: Arc<Vec<u8>>,
    pub cookie: Arc<Vec<u8>>,
}

/// Reads a sound format description; none for any other object.
pub(crate) fn sound_description(description: Id) -> Option<SoundDescription> {
    let format = format_of(description)?;
    let (layout, cookie) = kept()
        .as_ref()
        .and_then(|table| {
            let entry = table.get(&description)?;
            Some((entry.layout.clone(), entry.cookie.clone()))
        })
        .unwrap_or_default();
    Some(SoundDescription { format, layout, cookie })
}

/// A game's bytes, or none.
///
/// # Safety
/// `bytes` points at `size` bytes unless `size` is zero.
unsafe fn copied(bytes: *const u8, size: usize) -> Arc<Vec<u8>> {
    if bytes.is_null() || size == 0 {
        Arc::default()
    } else {
        Arc::new(std::slice::from_raw_parts(bytes, size).to_vec())
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create(
    _allocator: usize,
    format: *const u8,
    layout_size: usize,
    layout: *const u8,
    cookie_size: usize,
    cookie: *const u8,
    extensions: Id,
    out: *mut Id,
) -> i32 {
    if format.is_null() || out.is_null() {
        return PARAMETER_WRONG;
    }
    let description = make_audio_description_part(Asbd::read(format), extensions);
    let (cookie, layout) = (copied(cookie, cookie_size), copied(layout, layout_size));
    with(description, |entry| {
        entry.cookie = cookie;
        entry.layout = layout;
    });
    *out = description;
    0
}

/// Gives the address and length of bytes that live as long as the description.
unsafe fn lend(bytes: Arc<Vec<u8>>, size: *mut usize) -> *const u8 {
    if !size.is_null() {
        *size = bytes.len();
    }
    if bytes.is_empty() {
        std::ptr::null()
    } else {
        bytes.as_ptr()
    }
}

unsafe extern "C" fn cookie(description: Id, size: *mut usize) -> *const u8 {
    let bytes = kept()
        .as_ref()
        .and_then(|table| Some(table.get(&description)?.cookie.clone()));
    lend(bytes.unwrap_or_default(), size)
}

unsafe extern "C" fn layout(description: Id, size: *mut usize) -> *const u8 {
    let bytes = kept()
        .as_ref()
        .and_then(|table| Some(table.get(&description)?.layout.clone()));
    lend(bytes.unwrap_or_default(), size)
}

/// The layout tag a description states, or the usual one for its number of channels.
fn layout_tag(description: Id, format: &Asbd) -> u32 {
    let stated = with(description, |entry| {
        let bytes = entry.layout.get(..4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    });
    stated.unwrap_or(match format.channels {
        1 => MONO,
        2 => STEREO,
        channels => DISCRETE_IN_ORDER | channels.min(0xFFFF),
    })
}

fn extract_audio_specific_config(cookie: &[u8]) -> Option<&[u8]> {
    if cookie.len() < 2 {
        return None;
    }
    // Check if the cookie is an MPEG-4 `esds` descriptor tree (tag 0x03..=0x05).
    if matches!(cookie[0], 0x03..=0x05) {
        let mut cursor = 0usize;
        while cursor + 2 <= cookie.len() {
            let tag = cookie[cursor];
            cursor += 1;
            let mut length = 0usize;
            for _ in 0..4 {
                if cursor >= cookie.len() {
                    return None;
                }
                let byte = cookie[cursor];
                cursor += 1;
                length = (length << 7) | usize::from(byte & 0x7F);
                if byte & 0x80 == 0 {
                    break;
                }
            }
            if cursor + length > cookie.len() {
                break;
            }
            match tag {
                0x05 => return Some(&cookie[cursor..cursor + length]),
                0x03 => cursor += 3,
                0x04 => cursor += 13,
                _ => cursor += length,
            }
        }
    }
    Some(cookie)
}

fn default_layout_for_channels(channels: u32) -> u32 {
    match channels {
        1 => MONO,
        2 => STEREO,
        count => DISCRETE_IN_ORDER | count.min(0xFFFF),
    }
}

/// Builds a richest-first format list, expanding HE-AAC (SBR) and HE-AACv2 (PS) when a magic cookie is present.
fn build_format_items(description: Id, format: Asbd) -> Vec<FormatItem> {
    let base_layout = layout_tag(description, &format);
    let cookie = with(description, |entry| entry.cookie.clone());
    if cookie.is_empty() {
        return vec![FormatItem {
            format,
            layout_tag: base_layout,
        }];
    }
    if format.format == FORMAT_AAC_HE_VERSION_TWO {
        let base_rate = if format.rate >= 32_000.0 {
            format.rate / 2.0
        } else {
            format.rate
        };
        let he_item = FormatItem {
            format: Asbd {
                format: FORMAT_AAC_HE,
                channels: 1,
                ..format
            },
            layout_tag: MONO,
        };
        let lc_item = FormatItem {
            format: Asbd {
                format: FORMAT_AAC_LC,
                rate: base_rate,
                channels: 1,
                frames_per_packet: 1024,
                ..format
            },
            layout_tag: MONO,
        };
        return vec![
            FormatItem {
                format,
                layout_tag: base_layout,
            },
            he_item,
            lc_item,
        ];
    }
    if format.format == FORMAT_AAC_HE {
        let base_rate = if format.rate >= 32_000.0 {
            format.rate / 2.0
        } else {
            format.rate
        };
        return vec![
            FormatItem {
                format,
                layout_tag: base_layout,
            },
            FormatItem {
                format: Asbd {
                    format: FORMAT_AAC_LC,
                    rate: base_rate,
                    frames_per_packet: 1024,
                    ..format
                },
                layout_tag: base_layout,
            },
        ];
    }
    if format.format == FORMAT_AAC_LC {
        if let Some(config) = extract_audio_specific_config(&cookie) {
            if config.len() >= 2 {
                let object_type = config[0] >> 3;
                let freq_index = ((config[0] & 0x07) << 1) | (config[1] >> 7);
                let channel_config = u32::from((config[1] >> 3) & 0x0F);
                let base_rate = AAC_SAMPLE_RATES
                    .get(usize::from(freq_index))
                    .copied()
                    .unwrap_or(format.rate);
                if object_type == 5 || object_type == 29 {
                    let ext_rate = if config.len() >= 3 {
                        let ext_index = ((config[1] & 0x07) << 1) | (config[2] >> 7);
                        AAC_SAMPLE_RATES
                            .get(usize::from(ext_index))
                            .copied()
                            .unwrap_or(base_rate * 2.0)
                    } else {
                        base_rate * 2.0
                    };
                    let channels = if channel_config > 0 {
                        channel_config
                    } else {
                        format.channels.max(1)
                    };
                    let mut list = Vec::new();
                    if object_type == 29 {
                        list.push(FormatItem {
                            format: Asbd {
                                format: FORMAT_AAC_HE_VERSION_TWO,
                                rate: ext_rate,
                                channels: 2,
                                frames_per_packet: 2048,
                                ..format
                            },
                            layout_tag: STEREO,
                        });
                    }
                    list.push(FormatItem {
                        format: Asbd {
                            format: FORMAT_AAC_HE,
                            rate: ext_rate,
                            channels,
                            frames_per_packet: 2048,
                            ..format
                        },
                        layout_tag: default_layout_for_channels(channels),
                    });
                    list.push(FormatItem {
                        format: Asbd {
                            format: FORMAT_AAC_LC,
                            rate: base_rate,
                            channels,
                            frames_per_packet: 1024,
                            ..format
                        },
                        layout_tag: default_layout_for_channels(channels),
                    });
                    return list;
                }
            }
        }
    }
    vec![FormatItem {
        format,
        layout_tag: base_layout,
    }]
}

fn items(description: Id) -> Option<Arc<Vec<FormatItem>>> {
    let format = format_of(description)?;
    if let Some(items) = with(description, |entry| entry.items.clone()) {
        return Some(items);
    }
    let made = Arc::new(build_format_items(description, format));
    Some(with(description, |entry| entry.items.get_or_insert(made).clone()))
}

unsafe extern "C" fn format_list(description: Id, size: *mut usize) -> *const FormatItem {
    let found = items(description);
    if !size.is_null() {
        *size = found.as_ref().map_or(0, |items| std::mem::size_of_val(&items[..]));
    }
    found.map_or(std::ptr::null(), |items| items.as_ptr())
}

/// The list is kept richest first.
extern "C" fn richest(description: Id) -> *const FormatItem {
    items(description).map_or(std::ptr::null(), |items| items.as_ptr())
}

extern "C" fn most_compatible(description: Id) -> *const FormatItem {
    items(description)
        .and_then(|items| items.last().map(std::ptr::from_ref))
        .unwrap_or(std::ptr::null())
}

fn same_extensions(first: Id, second: Id) -> bool {
    let extensions = |description: Id| with_part_ref(description, |part| part.extensions).unwrap_or(0);
    let (first, second) = (extensions(first), extensions(second));
    first == second || (first != 0 && second != 0 && runtime::send(first, "isEqual:", &[second]) != 0)
}

unsafe extern "C" fn equal(first: Id, second: Id, mask: u32, equal_parts: *mut u32) -> u8 {
    let (Some(one), Some(other)) = (format_of(first), format_of(second)) else {
        if !equal_parts.is_null() {
            *equal_parts = 0;
        }
        return u8::from(first == second);
    };
    let bytes = |description: Id| with(description, |entry| (entry.cookie.clone(), entry.layout.clone()));
    let ((cookie, layout), (other_cookie, other_layout)) = (bytes(first), bytes(second));
    let mut matching = 0;
    for (bit, same) in [
        (SAME_STREAM, one == other),
        (SAME_COOKIE, cookie == other_cookie),
        (SAME_LAYOUT, layout == other_layout),
        (SAME_EXTENSIONS, same_extensions(first, second)),
    ] {
        if same {
            matching |= bit;
        }
    }
    if !equal_parts.is_null() {
        *equal_parts = matching;
    }
    u8::from(mask & !matching == 0)
}

/// One description standing for several: the richest one's format, with all of them listed.
unsafe extern "C" fn summary(_allocator: usize, descriptions: Id, _flags: u32, out: *mut Id) -> i32 {
    if out.is_null() || !collections::is_array(descriptions) {
        return PARAMETER_WRONG;
    }
    let mut all: Vec<(Id, FormatItem)> = Vec::new();
    for description in collections::array_items(descriptions) {
        let Some(items) = items(description) else {
            return PARAMETER_WRONG;
        };
        all.extend(items.iter().map(|&item| (description, item)));
    }
    let weight = |item: &FormatItem| (item.format.channels, item.format.rate as u64, item.format.bits);
    all.sort_by_key(|(_, item)| std::cmp::Reverse(weight(item)));
    let Some(&(first, item)) = all.first() else {
        return PARAMETER_WRONG;
    };
    let extensions = with_part_ref(first, |part| part.extensions).unwrap_or(0);
    let description = make_audio_description_part(item.format, extensions);
    let (cookie, layout) = with(first, |entry| (entry.cookie.clone(), entry.layout.clone()));
    let listed = Arc::new(all.into_iter().map(|(_, item)| item).collect());
    with(description, |entry| {
        entry.cookie = cookie;
        entry.layout = layout;
        entry.items = Some(listed);
    });
    *out = description;
    0
}
