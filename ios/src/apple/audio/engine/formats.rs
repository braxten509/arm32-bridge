//! `AVAudioFormat` and `AVAudioChannelLayout`: how samples lie in memory.
//!
//! Used by `super::{buffers, files, converters, engine_objects, node_objects}`. Uses
//! `crate::apple::audio::audio_file::Asbd` (the C stream description both of Apple's sound systems
//! share), `core_data` strings, numbers and dictionaries, and `shared::{counted, object}`.
//!
//! Main parts, in order: the format table, `Shape` helpers other files use (`format_of`,
//! `make_format`, `standard`), registration, making formats, reading them, and channel layouts.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::audio::audio_file::{pcm, Asbd, FLAG_BIG_ENDIAN, FLAG_FLOAT, FLAG_NON_INTERLEAVED, LPCM};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `AVAudioCommonFormat`.
const KIND_FLOAT_32: usize = 1;
const KIND_FLOAT_64: usize = 2;
const KIND_INTEGER_16: usize = 3;
const KIND_INTEGER_32: usize = 4;

/// The most channels that need no layout naming each of them.
const MOST_PLAIN_CHANNELS: u32 = 2;

/// `kAudioChannelLayoutTag_*`: the low half of a tag is its number of channels.
const TAG_COUNT_MASK: usize = 0xFFFF;
const TAG_USE_DESCRIPTIONS: usize = 0;
const TAG_USE_BITMAP: usize = 1 << 16;
const LAYOUT_HEAD_WORDS: usize = 3;
/// A channel description: label, flags and three coordinates.
const DESCRIPTION_WORDS: usize = 5;

/// `kAudioChannelLayoutTag_Mono` and `kAudioChannelLayoutTag_Stereo`.
const TAG_MONO: u32 = (100 << 16) | 1;
const TAG_STEREO: u32 = (101 << 16) | 2;

/// The words of every `AVAudioChannelLayout`, whose address `layout` hands out.
static LAYOUTS: Mutex<Option<HashMap<Id, Box<[u32]>>>> = Mutex::new(None);

/// Every format's stream description and optional explicit `AVAudioCommonFormat` (for unknown kinds).
static FORMATS: Mutex<Option<HashMap<Id, (Box<Asbd>, Option<usize>)>>> = Mutex::new(None);

fn formats() -> MutexGuard<'static, Option<HashMap<Id, (Box<Asbd>, Option<usize>)>>> {
    FORMATS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The stream description of an `AVAudioFormat`; `None` for nil and other objects.
pub fn format_of(format: Id) -> Option<Asbd> {
    formats().as_ref()?.get(&format).map(|(description, _)| **description)
}

/// Makes an autoreleased `AVAudioFormat`.
pub fn make_format(description: Asbd) -> Id {
    let format = runtime::alloc_instance(runtime::class_named("AVAudioFormat"));
    counted::autorelease(fill(format, description, None))
}

/// Makes an autoreleased `AVAudioFormat` carrying a mono or stereo `AVAudioChannelLayout`.
pub fn make_format_with_layout(description: Asbd) -> Id {
    let format = runtime::alloc_instance(runtime::class_named("AVAudioFormat"));
    let tag = match description.channels {
        1 => Some(TAG_MONO),
        2 => Some(TAG_STEREO),
        _ => None,
    };
    if let Some(tag) = tag {
        let layout = layout_init_with_tag(
            runtime::alloc_instance(runtime::class_named("AVAudioChannelLayout")),
            0,
            tag,
        );
        property_set_object(format, "layout", layout);
        counted::release(layout);
    }
    counted::autorelease(fill(format, description, None))
}

/// Apple's own favorite: 32-bit floats, each channel by itself.
pub fn standard(rate: f64, channels: u32) -> Asbd {
    common(KIND_FLOAT_32, rate, channels, false)
}

/// A format of one of the common kinds, or a blank one for another number.
pub fn common(kind: usize, rate: f64, channels: u32, together: bool) -> Asbd {
    let (bits, float) = match kind {
        KIND_FLOAT_32 => (32, true),
        KIND_FLOAT_64 => (64, true),
        KIND_INTEGER_16 => (16, false),
        KIND_INTEGER_32 => (32, false),
        _ => return Asbd::default(),
    };
    let mut format = pcm(rate, channels, bits, float, false);
    if !together {
        format.flags |= FLAG_NON_INTERLEAVED;
        format.bytes_per_frame = bits / 8;
        format.bytes_per_packet = bits / 8;
    }
    format
}

/// Whether sound can be made at `rate` at all.
pub fn is_usable_rate(rate: f64) -> bool {
    const SLOWEST: f64 = 100.0;
    const FASTEST: f64 = 3_072_000.0;
    (SLOWEST..=FASTEST).contains(&rate)
}

/// Whether `format` says how plain samples lie in memory, without contradicting itself.
pub fn is_sound(format: &Asbd) -> bool {
    const MOST_CHANNELS: u32 = 64;
    let whole = matches!(format.bits, 8 | 16 | 24 | 32 | 64) && (1..=MOST_CHANNELS).contains(&format.channels);
    let samples_per_frame = if is_together(format) { format.channels } else { 1 };
    format.format == LPCM && whole && format.bytes_per_frame >= format.bits / 8 * samples_per_frame
}

fn kind_of(format: &Asbd) -> usize {
    if format.format != LPCM || format.flags & FLAG_BIG_ENDIAN != 0 {
        return 0;
    }
    match (format.flags & FLAG_FLOAT != 0, format.bits) {
        (true, 32) => KIND_FLOAT_32,
        (true, 64) => KIND_FLOAT_64,
        (false, 16) => KIND_INTEGER_16,
        (false, 32) => KIND_INTEGER_32,
        _ => 0,
    }
}

pub fn is_together(format: &Asbd) -> bool {
    format.flags & FLAG_NON_INTERLEAVED == 0
}

pub(super) fn register() {
    let class = define_class("AVAudioFormat", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithStreamDescription:", init_with_description as usize),
            (
                "initWithStreamDescription:channelLayout:",
                init_with_description_and_layout as usize,
            ),
            ("initStandardFormatWithSampleRate:channels:", init_standard as usize),
            (
                "initStandardFormatWithSampleRate:channelLayout:",
                init_standard_with_layout as usize,
            ),
            (
                "initWithCommonFormat:sampleRate:channels:interleaved:",
                init_common as usize,
            ),
            (
                "initWithCommonFormat:sampleRate:interleaved:channelLayout:",
                init_common_with_layout as usize,
            ),
            ("initWithSettings:", init_with_settings as usize),
            ("isStandard", is_standard as usize),
            ("commonFormat", common_format as usize),
            ("channelCount", channel_count as usize),
            ("sampleRate", sample_rate as usize),
            ("isInterleaved", is_interleaved as usize),
            ("streamDescription", stream_description as usize),
            ("channelLayout", channel_layout as usize),
            ("magicCookie", magic_cookie as usize),
            ("setMagicCookie:", set_magic_cookie as usize),
            ("settings", settings as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    type_ids::bind_counted_class(class);
    register_layout();
}

fn register_layout() {
    let layout = define_class("AVAudioChannelLayout", "NSObject", 8);
    methods(
        layout,
        &[
            ("initWithLayoutTag:", layout_init_with_tag as usize),
            ("initWithLayout:", layout_init_with_layout as usize),
            ("layoutTag", layout_tag as usize),
            ("layout", layout_words as usize),
            ("channelCount", layout_channel_count as usize),
        ],
    );
    class_methods(
        layout,
        &[
            ("layoutWithLayoutTag:", layout_with_tag as usize),
            ("layoutWithLayout:", layout_with_layout as usize),
        ],
    );
    type_ids::bind_counted_class(layout);
}

// ----- Making formats -----

fn fill(this: Id, description: Asbd, explicit_kind: Option<usize>) -> Id {
    formats()
        .get_or_insert_with(HashMap::new)
        .insert(this, (Box::new(description), explicit_kind));
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            formats().as_mut().and_then(|formats| formats.remove(&gone));
        });
    }
    this
}

/// Fills `this`, or gives nil when nothing says what more than two channels are.
fn fill_plain(this: Id, description: Asbd) -> Id {
    match description.channels > MOST_PLAIN_CHANNELS {
        true => 0,
        false => fill(this, description, None),
    }
}

fn fill_with_layout(this: Id, mut description: Asbd, layout: Id) -> Id {
    if layout == 0 {
        return fill_plain(this, description);
    }
    let channels = channels_of_layout(layout);
    if description.channels != channels && is_together(&description) {
        let bytes = description.bits.div_ceil(8) * channels;
        (description.bytes_per_frame, description.bytes_per_packet) = (bytes, bytes);
    }
    description.channels = channels;
    property_set_object(this, "layout", layout);
    fill(this, description, None)
}

extern "C" fn init_with_description(this: Id, _: Sel, description: *const u8) -> Id {
    if description.is_null() {
        return 0;
    }
    fill_plain(this, unsafe { Asbd::read(description) })
}

extern "C" fn init_with_description_and_layout(this: Id, _: Sel, description: *const u8, layout: Id) -> Id {
    if description.is_null() {
        return 0;
    }
    let description = unsafe { Asbd::read(description) };
    match layout {
        0 => fill_plain(this, description),
        _ => {
            property_set_object(this, "layout", layout);
            fill(this, description, None)
        }
    }
}

extern "C" fn init_standard(this: Id, _: Sel, rate: f64, channels: u32) -> Id {
    fill_plain(this, standard(rate, channels))
}

extern "C" fn init_standard_with_layout(this: Id, _: Sel, rate: f64, layout: Id) -> Id {
    fill_with_layout(this, standard(rate, 0), layout)
}

extern "C" fn init_common(this: Id, _: Sel, kind: usize, rate: f64, channels: u32, together: u8) -> Id {
    let description = common(kind, rate, channels, together != 0);
    if description.channels > MOST_PLAIN_CHANNELS {
        return 0;
    }
    let explicit = (!matches!(kind, 0..=4)).then_some(kind);
    fill(this, description, explicit)
}

extern "C" fn init_common_with_layout(this: Id, _: Sel, kind: usize, rate: f64, together: u8, layout: Id) -> Id {
    let channels = channels_of_layout(layout);
    fill_with_layout(this, common(kind, rate, channels, together != 0), layout)
}

/// The format a settings dictionary asks for; missing numbers are filled in from a CD's.
pub fn from_settings(settings: Id) -> Asbd {
    const CD_RATE: f64 = 44100.0;
    const PLAIN_BITS: u32 = 16;
    let value = |key: &str| match settings {
        0 => 0,
        _ => runtime::send(settings, "objectForKey:", &[string::make(key)]),
    };
    let number = |key: &str| {
        Some(value(key))
            .filter(|&found| found != 0)
            .map(collections::number_as_f64)
    };
    let flag = |key: &str| number(key).is_some_and(|flag| flag != 0.0);
    let rate = number("AVSampleRateKey").unwrap_or(CD_RATE);
    let channels = number("AVNumberOfChannelsKey").unwrap_or(2.0) as u32;
    let format = number("AVFormatIDKey").map_or(LPCM, |format| format as u32);
    if format != LPCM {
        return Asbd {
            rate,
            format,
            channels,
            ..Asbd::default()
        };
    }
    let bits = number("AVLinearPCMBitDepthKey").map_or(PLAIN_BITS, |bits| bits as u32);
    let mut description = pcm(
        rate,
        channels,
        bits,
        flag("AVLinearPCMIsFloatKey"),
        flag("AVLinearPCMIsBigEndianKey"),
    );
    if flag("AVLinearPCMIsNonInterleaved") {
        description.flags |= FLAG_NON_INTERLEAVED;
        description.bytes_per_frame = bits.div_ceil(8);
        description.bytes_per_packet = bits.div_ceil(8);
    }
    description
}

extern "C" fn init_with_settings(this: Id, _: Sel, settings: Id) -> Id {
    fill_plain(this, from_settings(settings))
}

// ----- Reading formats -----

fn shape(this: Id) -> Asbd {
    format_of(this).unwrap_or_default()
}

extern "C" fn is_standard(this: Id, _: Sel) -> bool {
    let format = shape(this);
    kind_of(&format) == KIND_FLOAT_32 && !is_together(&format)
}

extern "C" fn common_format(this: Id, _: Sel) -> usize {
    let explicit = formats()
        .as_ref()
        .and_then(|table| table.get(&this))
        .and_then(|(_, kind)| *kind);
    explicit.unwrap_or_else(|| kind_of(&shape(this)))
}

extern "C" fn channel_count(this: Id, _: Sel) -> u32 {
    shape(this).channels
}

extern "C" fn sample_rate(this: Id, _: Sel) -> f64 {
    shape(this).rate
}

extern "C" fn is_interleaved(this: Id, _: Sel) -> bool {
    is_together(&shape(this))
}

extern "C" fn stream_description(this: Id, _: Sel) -> *const Asbd {
    formats()
        .as_ref()
        .and_then(|formats| formats.get(&this))
        .map_or(std::ptr::null(), |(description, _)| &**description)
}

extern "C" fn channel_layout(this: Id, _: Sel) -> Id {
    property_get(this, "layout").unwrap_or(0) as Id
}

extern "C" fn magic_cookie(this: Id, _: Sel) -> Id {
    property_get(this, "cookie").unwrap_or(0) as Id
}

extern "C" fn set_magic_cookie(this: Id, _: Sel, cookie: Id) {
    property_set_object(this, "cookie", cookie);
}

extern "C" fn settings(this: Id, _: Sel) -> Id {
    settings_of(&shape(this))
}

pub fn settings_of(format: &Asbd) -> Id {
    let mut pairs = vec![
        ("AVFormatIDKey", collections::number_int(format.format as i64)),
        ("AVSampleRateKey", collections::number_float(format.rate)),
        ("AVNumberOfChannelsKey", collections::number_int(format.channels as i64)),
    ];
    if format.format == LPCM {
        pairs.push(("AVLinearPCMBitDepthKey", collections::number_int(format.bits as i64)));
        for (key, flag) in [
            ("AVLinearPCMIsFloatKey", FLAG_FLOAT),
            ("AVLinearPCMIsBigEndianKey", FLAG_BIG_ENDIAN),
            ("AVLinearPCMIsNonInterleaved", FLAG_NON_INTERLEAVED),
        ] {
            pairs.push((key, collections::number_bool(format.flags & flag != 0)));
        }
    }
    let pairs: Vec<_> = pairs
        .into_iter()
        .map(|(key, value)| (string::hand_out(key), value))
        .collect();
    collections::dictionary_from(&pairs)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other
        || match (format_of(this), format_of(other)) {
            (Some(one), Some(two)) => words(&one) == words(&two),
            _ => false,
        }
}

/// Everything that tells two formats apart, as whole numbers.
fn words(format: &Asbd) -> [u64; 5] {
    [
        format.rate.to_bits(),
        (format.format as u64) << 32 | format.flags as u64,
        (format.bytes_per_packet as u64) << 32 | format.frames_per_packet as u64,
        (format.bytes_per_frame as u64) << 32 | format.channels as u64,
        format.bits as u64,
    ]
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    words(&shape(this))
        .iter()
        .fold(0u64, |sum, &word| sum.rotate_left(7) ^ word) as usize
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let format = shape(this);
    let head = format!(
        "<AVAudioFormat {this:#x}: {:2} ch, {:6} Hz",
        format.channels, format.rate
    );
    if format.channels == 0 && format.format == LPCM {
        let endian = if format.flags & FLAG_BIG_ENDIAN != 0 {
            "big"
        } else {
            "little"
        };
        let sample = if format.flags & FLAG_FLOAT != 0 {
            "float"
        } else {
            "signed integer"
        };
        let order = if is_together(&format) { "" } else { ", deinterleaved" };
        return string::hand_out(&format!(
            "{head}, lpcm ({:#010x}) {}-bit {endian}-endian {sample}{order}>",
            format.flags, format.bits
        ));
    }
    let kind = match kind_of(&format) {
        KIND_FLOAT_32 => "Float32",
        KIND_FLOAT_64 => "Float64",
        KIND_INTEGER_16 => "Int16",
        KIND_INTEGER_32 => "Int32",
        _ if format.format == 0 => return string::hand_out(&format!("{head}>")),
        _ => {
            let code = String::from_utf8_lossy(&format.format.to_be_bytes()).into_owned();
            return string::hand_out(&format!("{head}, {code} ({:#010x})>", format.flags));
        }
    };
    let order = match (format.channels > 1, is_together(&format)) {
        (false, _) => "",
        (true, true) => ", interleaved",
        (true, false) => ", deinterleaved",
    };
    string::hand_out(&format!("{head}, {kind}{order}>"))
}

/// Formats never change, so a copy is the format itself.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

// ----- Channel layouts -----

fn channels_of_layout(layout: Id) -> u32 {
    match layout {
        0 => 0,
        _ => layout_channel_count(layout, 0),
    }
}

extern "C" fn layout_init_with_tag(this: Id, _: Sel, tag: u32) -> Id {
    // These two tags promise more words after them, which a tag alone does not have.
    if tag as usize == TAG_USE_DESCRIPTIONS || tag as usize == TAG_USE_BITMAP {
        return 0;
    }
    keep_layout(this, &[tag, 0, 0])
}

/// Keeps a layout's words, with room for the one description Apple's structure always has.
fn keep_layout(this: Id, words: &[u32]) -> Id {
    let count = words.len().max(LAYOUT_HEAD_WORDS + DESCRIPTION_WORDS);
    let mut kept = vec![0u32; count];
    kept[..words.len()].copy_from_slice(words);
    let mut layouts = LAYOUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    layouts
        .get_or_insert_with(HashMap::new)
        .insert(this, kept.into_boxed_slice());
    drop(layouts);
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            let mut layouts = LAYOUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            layouts.as_mut().and_then(|layouts| layouts.remove(&gone));
        });
    }
    this
}

extern "C" fn layout_init_with_layout(this: Id, _: Sel, layout: *const u32) -> Id {
    if layout.is_null() {
        return 0;
    }
    const MOST_DESCRIPTIONS: usize = 1024;
    let word = |index: usize| unsafe { layout.add(index).read_unaligned() };
    // Only this kind of layout has descriptions after its head.
    let described = match word(0) as usize {
        TAG_USE_DESCRIPTIONS => (word(2) as usize).min(MOST_DESCRIPTIONS),
        _ => 0,
    };
    let count = LAYOUT_HEAD_WORDS + described * DESCRIPTION_WORDS;
    let mut words: Vec<u32> = (0..count).map(word).collect();
    words[2] = described as u32;
    keep_layout(this, &words)
}

extern "C" fn layout_with_tag(class: Id, _: Sel, tag: u32) -> Id {
    counted::autorelease(layout_init_with_tag(runtime::alloc_instance(class), 0, tag))
}

extern "C" fn layout_with_layout(class: Id, _: Sel, layout: *const u32) -> Id {
    counted::autorelease(layout_init_with_layout(runtime::alloc_instance(class), 0, layout))
}

extern "C" fn layout_words(this: Id, _: Sel) -> *const u32 {
    let layouts = LAYOUTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let words = layouts.as_ref().and_then(|layouts| layouts.get(&this));
    words.map_or(std::ptr::null(), |words| words.as_ptr())
}

extern "C" fn layout_tag(this: Id, selector: Sel) -> u32 {
    let words = layout_words(this, selector);
    if words.is_null() {
        return 0;
    }
    unsafe { *words }
}

extern "C" fn layout_channel_count(this: Id, selector: Sel) -> u32 {
    let words = layout_words(this, selector);
    if words.is_null() {
        return 0;
    }
    let [tag, bits, described] = [0, 1, 2].map(|index| unsafe { *words.add(index) });
    match tag as usize {
        TAG_USE_DESCRIPTIONS => described,
        TAG_USE_BITMAP => bits.count_ones(),
        tag => (tag & TAG_COUNT_MASK) as u32,
    }
}
