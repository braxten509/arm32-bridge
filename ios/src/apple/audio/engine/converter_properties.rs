//! The extended properties of `AVAudioConverter`: maps, cookies, priming and encoder settings.
//!
//! Used by `super::compressed_converter`, which registers these and tells them when a converter
//! goes. Uses `super::{compressed_converter, formats, packet_encoders}`,
//! `crate::apple::core_data::{collections, data, string}`, and `crate::apple::shared`.
//!
//! Main parts, in order: the priming table, `register` and `forget`, then each property.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::compressed_converter::{self, DEFAULT_BIT_RATE};
use super::formats::format_of;
use super::packet_encoders::AAC;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

/// The bit rates Apple offers for AAC.
const AAC_BIT_RATES: [i64; 11] = [
    32_000, 40_000, 48_000, 56_000, 64_000, 80_000, 96_000, 128_000, 160_000, 256_000, 320_000,
];
/// The sample rates AAC has numbers for.
const AAC_SAMPLE_RATES: [i64; 12] = [
    8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000, 88_200, 96_000,
];
/// `AVAudioConverterPrimeMethod_Normal`.
const PRIME_METHOD_NORMAL: u64 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct PrimeInfo {
    leading_frames: u32,
    trailing_frames: u32,
}

static PRIME_INFO_TABLE: Mutex<Option<HashMap<Id, PrimeInfo>>> = Mutex::new(None);

fn prime_infos() -> MutexGuard<'static, Option<HashMap<Id, PrimeInfo>>> {
    PRIME_INFO_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Installs the extended properties on the converter class.
pub(super) fn register(converter: Id) {
    methods(
        converter,
        &[
            ("channelMap", converter_channel_map as usize),
            ("setChannelMap:", converter_set_channel_map as usize),
            ("magicCookie", converter_magic_cookie as usize),
            ("setMagicCookie:", converter_set_magic_cookie as usize),
            ("dither", converter_dither as usize),
            ("setDither:", converter_set_dither as usize),
            ("sampleRateConverterAlgorithm", converter_rate_algorithm as usize),
            (
                "setSampleRateConverterAlgorithm:",
                converter_set_rate_algorithm as usize,
            ),
            ("primeMethod", converter_prime_method as usize),
            ("setPrimeMethod:", converter_set_prime_method as usize),
            ("primeInfo", converter_prime_info as usize),
            ("setPrimeInfo:", converter_set_prime_info as usize),
            ("bitRate", converter_bit_rate as usize),
            ("setBitRate:", converter_set_bit_rate as usize),
            ("bitRateStrategy", converter_bit_rate_strategy as usize),
            ("setBitRateStrategy:", converter_set_bit_rate_strategy as usize),
            ("maximumOutputPacketSize", converter_max_output_packet_size as usize),
            ("availableEncodeBitRates", converter_encode_bit_rates as usize),
            ("applicableEncodeBitRates", converter_encode_bit_rates as usize),
            ("availableEncodeSampleRates", converter_encode_sample_rates as usize),
            ("applicableEncodeSampleRates", converter_encode_sample_rates as usize),
            (
                "availableEncodeChannelLayoutTags",
                converter_encode_channel_tags as usize,
            ),
            ("audioSyncPacketFrequency", converter_asp_frequency as usize),
            ("setAudioSyncPacketFrequency:", converter_set_asp_frequency as usize),
            ("contentSource", converter_content_source as usize),
            ("setContentSource:", converter_set_content_source as usize),
            ("dynamicRangeControlConfiguration", converter_drc_configuration as usize),
            (
                "setDynamicRangeControlConfiguration:",
                converter_set_drc_configuration as usize,
            ),
        ],
    );
}

/// Drops what is kept for a converter that is gone.
pub(super) fn forget(converter: Id) {
    if let Some(table) = prime_infos().as_mut() {
        table.remove(&converter);
    }
}

extern "C" fn converter_channel_map(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "channelMap").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let output_channels = format_of(property_get(this, "to").unwrap_or(0) as Id)
        .map(|format| format.channels as usize)
        .unwrap_or(2);
    let numbers: Vec<Id> = (0..output_channels)
        .map(|index| collections::number_int(index as i64))
        .collect();
    collections::array_autoreleased(&numbers)
}

extern "C" fn converter_set_channel_map(this: Id, _: Sel, map: Id) {
    let items = collections::array_items(map);
    let stored = collections::array_from(&items);
    property_set_object(this, "channelMap", stored);
    counted::release(stored);
}

extern "C" fn converter_magic_cookie(this: Id, _: Sel) -> Id {
    match compressed_converter::cookie_of(this) {
        Some(cookie) => counted::autorelease(data::make(&cookie)),
        None => property_get(this, "magicCookie").unwrap_or(0) as Id,
    }
}

extern "C" fn converter_set_magic_cookie(this: Id, _: Sel, cookie: Id) {
    property_set_object(this, "magicCookie", cookie);
    compressed_converter::set_cookie(this, cookie);
}

extern "C" fn converter_dither(this: Id, _: Sel) -> bool {
    property_get(this, "dither").unwrap_or(0) != 0
}

extern "C" fn converter_set_dither(this: Id, _: Sel, enabled: bool) {
    property_set(this, "dither", u64::from(enabled));
}

extern "C" fn converter_rate_algorithm(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "sampleRateConverterAlgorithm").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("AVSampleRateConverterAlgorithm_Normal")
    }
}

extern "C" fn converter_set_rate_algorithm(this: Id, _: Sel, algorithm: Id) {
    property_set_object(this, "sampleRateConverterAlgorithm", algorithm);
}

extern "C" fn converter_prime_method(this: Id, _: Sel) -> isize {
    property_get(this, "primeMethod").unwrap_or(PRIME_METHOD_NORMAL) as isize
}

extern "C" fn converter_set_prime_method(this: Id, _: Sel, method: isize) {
    property_set(this, "primeMethod", method as u64);
}

extern "C" fn converter_prime_info(this: Id, _: Sel) -> PrimeInfo {
    prime_infos()
        .as_ref()
        .and_then(|table| table.get(&this).copied())
        .unwrap_or_default()
}

extern "C" fn converter_set_prime_info(this: Id, _: Sel, info: PrimeInfo) {
    prime_infos().get_or_insert_with(HashMap::new).insert(this, info);
}

extern "C" fn converter_bit_rate(this: Id, _: Sel) -> isize {
    property_get(this, "bitRate").unwrap_or(DEFAULT_BIT_RATE as u64) as isize
}

extern "C" fn converter_set_bit_rate(this: Id, _: Sel, bit_rate: isize) {
    property_set(this, "bitRate", bit_rate as u64);
    compressed_converter::set_bit_rate(this, bit_rate.clamp(0, u32::MAX as isize) as u32);
}

extern "C" fn converter_bit_rate_strategy(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "bitRateStrategy").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("AVAudioBitRateStrategy_Constant")
    }
}

extern "C" fn converter_set_bit_rate_strategy(this: Id, _: Sel, strategy: Id) {
    property_set_object(this, "bitRateStrategy", strategy);
}

extern "C" fn converter_max_output_packet_size(this: Id, _: Sel) -> isize {
    compressed_converter::largest_packet(this) as isize
}

/// The numbers Apple lists for AAC output; lossless and plain outputs have none.
fn aac_choices(this: Id, choices: &[i64]) -> Id {
    let target = format_of(property_get(this, "to").unwrap_or(0) as Id);
    let numbers: Vec<Id> = if target.is_some_and(|format| format.format == AAC) {
        choices.iter().map(|&choice| collections::number_int(choice)).collect()
    } else {
        Vec::new()
    };
    collections::array_autoreleased(&numbers)
}

extern "C" fn converter_encode_bit_rates(this: Id, _: Sel) -> Id {
    aac_choices(this, &AAC_BIT_RATES)
}

extern "C" fn converter_encode_sample_rates(this: Id, _: Sel) -> Id {
    aac_choices(this, &AAC_SAMPLE_RATES)
}

extern "C" fn converter_encode_channel_tags(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn converter_asp_frequency(this: Id, _: Sel) -> isize {
    property_get(this, "audioSyncPacketFrequency").unwrap_or(0) as isize
}

extern "C" fn converter_set_asp_frequency(this: Id, _: Sel, frequency: isize) {
    property_set(this, "audioSyncPacketFrequency", frequency as u64);
}

extern "C" fn converter_content_source(this: Id, _: Sel) -> isize {
    property_get(this, "contentSource").unwrap_or(-1i64 as u64) as isize
}

extern "C" fn converter_set_content_source(this: Id, _: Sel, source: isize) {
    property_set(this, "contentSource", source as u64);
}

extern "C" fn converter_drc_configuration(this: Id, _: Sel) -> isize {
    property_get(this, "dynamicRangeControlConfiguration").unwrap_or(0) as isize
}

extern "C" fn converter_set_drc_configuration(this: Id, _: Sel, configuration: isize) {
    property_set(this, "dynamicRangeControlConfiguration", configuration as u64);
}
