//! Global `AudioFile` format, extension, UTI, and MIME-type registry queries.
//!
//! Used by `audio_file::writer::register` to expose `AudioFileGetGlobalInfoSize` and
//! `AudioFileGetGlobalInfo`. Uses `audio_file`, `core_data::{collections, string}`, and
//! `loader::symbols`.
//!
//! Main parts, in order: file-type and property constants, `register()`, C ABI entry points,
//! and property value builders.

use super::{four, BAD_PROPERTY_SIZE, LPCM, PARAMETER, UNSUPPORTED_PROPERTY};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const WAVE_TYPE: u32 = four(b"WAVE");
const AIFF_TYPE: u32 = four(b"AIFF");
const AIFC_TYPE: u32 = four(b"AIFC");
const CAF_TYPE: u32 = four(b"caff");
const MP3_TYPE: u32 = four(b"MPG3");
const APPLE_MPEG4_TYPE: u32 = four(b"m4af");
const MP4_TYPE: u32 = four(b"mp4f");
const ADTS_TYPE: u32 = four(b"adts");

const READABLE_TYPES: u32 = four(b"afrf");
const WRITABLE_TYPES: u32 = four(b"afwf");
const FILE_TYPE_NAME: u32 = four(b"ftnm");
const AVAILABLE_FORMAT_IDS: u32 = four(b"fmid");
const AVAILABLE_STREAM_DESCRIPTIONS: u32 = four(b"sdid");
const EXTENSIONS_FOR_TYPE: u32 = four(b"fext");
const ALL_EXTENSIONS: u32 = four(b"alxt");
const UTIS_FOR_TYPE: u32 = four(b"futi");
const ALL_UTIS: u32 = four(b"auti");
const MIME_TYPES_FOR_TYPE: u32 = four(b"fmim");
const ALL_MIME_TYPES: u32 = four(b"amim");
const TYPES_FOR_EXTENSION: u32 = four(b"tfex");
const TYPES_FOR_UTI: u32 = four(b"tfut");
const TYPES_FOR_MIME_TYPE: u32 = four(b"tfmi");

/// Registers `AudioFileGetGlobalInfoSize` and `AudioFileGetGlobalInfo`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioFileGetGlobalInfoSize", get_global_info_size as usize);
    registry.function("AudioFileGetGlobalInfo", get_global_info as usize);
}

extern "C" fn get_global_info_size(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    out_size: *mut u32,
) -> i32 {
    if out_size.is_null() {
        return PARAMETER;
    }
    let Some(bytes) = global_info_bytes(property_id, specifier_size, specifier) else {
        return UNSUPPORTED_PROPERTY;
    };
    unsafe { *out_size = bytes.len() as u32 };
    0
}

extern "C" fn get_global_info(
    property_id: u32,
    specifier_size: u32,
    specifier: *const u8,
    io_size: *mut u32,
    out_data: *mut u8,
) -> i32 {
    if io_size.is_null() || out_data.is_null() {
        return PARAMETER;
    }
    let Some(bytes) = global_info_bytes(property_id, specifier_size, specifier) else {
        return UNSUPPORTED_PROPERTY;
    };
    let room = unsafe { *io_size } as usize;
    if room < bytes.len() {
        return BAD_PROPERTY_SIZE;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_data, bytes.len());
        *io_size = bytes.len() as u32;
    }
    0
}

fn cf_string_array(values: &[&str]) -> Vec<u8> {
    let items: Vec<Id> = values.iter().map(|text| string::hand_out(text)).collect();
    collections::array_from(&items).to_ne_bytes().to_vec()
}

fn global_info_bytes(property_id: u32, specifier_size: u32, specifier: *const u8) -> Option<Vec<u8>> {
    let readable = [
        WAVE_TYPE,
        AIFF_TYPE,
        AIFC_TYPE,
        CAF_TYPE,
        MP3_TYPE,
        APPLE_MPEG4_TYPE,
        MP4_TYPE,
        ADTS_TYPE,
    ];
    let writable = [WAVE_TYPE, CAF_TYPE, AIFF_TYPE, AIFC_TYPE];
    match property_id {
        READABLE_TYPES => Some(readable.iter().flat_map(|tag| tag.to_ne_bytes()).collect()),
        WRITABLE_TYPES => Some(writable.iter().flat_map(|tag| tag.to_ne_bytes()).collect()),
        FILE_TYPE_NAME if !specifier.is_null() && specifier_size >= 4 => {
            let file_type = unsafe { *(specifier as *const u32) };
            let label = match file_type {
                WAVE_TYPE => "WAVE",
                AIFF_TYPE => "AIFF",
                AIFC_TYPE => "AIFC",
                CAF_TYPE => "CoreAudio",
                MP3_TYPE => "MP3",
                APPLE_MPEG4_TYPE => "Apple MPEG-4 Audio",
                MP4_TYPE => "MPEG-4 Audio",
                ADTS_TYPE => "AAC ADTS",
                _ => "Audio",
            };
            Some(string::make(label).to_ne_bytes().to_vec())
        }
        AVAILABLE_FORMAT_IDS => Some(
            [LPCM, four(b"ima4"), four(b"aac ")]
                .iter()
                .flat_map(|id| id.to_ne_bytes())
                .collect(),
        ),
        AVAILABLE_STREAM_DESCRIPTIONS => {
            let pcm = super::pcm(44100.0, 2, 16, false, false);
            let raw: [u8; 40] = unsafe { std::mem::transmute(pcm) };
            Some(raw.to_vec())
        }
        EXTENSIONS_FOR_TYPE if !specifier.is_null() && specifier_size >= 4 => {
            let file_type = unsafe { *(specifier as *const u32) };
            let extensions: &[&str] = match file_type {
                WAVE_TYPE => &["wav", "wave"],
                AIFF_TYPE => &["aiff", "aif"],
                AIFC_TYPE => &["aifc", "aiff"],
                CAF_TYPE => &["caf"],
                MP3_TYPE => &["mp3"],
                APPLE_MPEG4_TYPE => &["m4a"],
                MP4_TYPE => &["mp4"],
                ADTS_TYPE => &["aac", "adts"],
                _ => &[],
            };
            Some(cf_string_array(extensions))
        }
        ALL_EXTENSIONS => Some(cf_string_array(&[
            "wav", "aiff", "aifc", "caf", "mp3", "m4a", "mp4", "aac",
        ])),
        UTIS_FOR_TYPE if !specifier.is_null() && specifier_size >= 4 => {
            let file_type = unsafe { *(specifier as *const u32) };
            let utis: &[&str] = match file_type {
                WAVE_TYPE => &["com.microsoft.waveform-audio"],
                AIFF_TYPE => &["public.aiff-audio"],
                AIFC_TYPE => &["public.aifc-audio"],
                CAF_TYPE => &["com.apple.coreaudio-format"],
                MP3_TYPE => &["public.mp3"],
                APPLE_MPEG4_TYPE => &["com.apple.m4a-audio"],
                MP4_TYPE => &["public.mpeg-4-audio"],
                ADTS_TYPE => &["public.aac-audio"],
                _ => &[],
            };
            Some(cf_string_array(utis))
        }
        ALL_UTIS => Some(cf_string_array(&[
            "com.microsoft.waveform-audio",
            "public.aiff-audio",
            "com.apple.coreaudio-format",
            "public.mp3",
            "com.apple.m4a-audio",
        ])),
        MIME_TYPES_FOR_TYPE if !specifier.is_null() && specifier_size >= 4 => {
            let file_type = unsafe { *(specifier as *const u32) };
            let mimes: &[&str] = match file_type {
                WAVE_TYPE => &["audio/wav", "audio/x-wav"],
                AIFF_TYPE | AIFC_TYPE => &["audio/aiff"],
                CAF_TYPE => &["audio/x-caf"],
                MP3_TYPE => &["audio/mpeg"],
                APPLE_MPEG4_TYPE | MP4_TYPE => &["audio/mp4"],
                ADTS_TYPE => &["audio/aac"],
                _ => &[],
            };
            Some(cf_string_array(mimes))
        }
        ALL_MIME_TYPES => Some(cf_string_array(&[
            "audio/wav",
            "audio/aiff",
            "audio/x-caf",
            "audio/mpeg",
            "audio/mp4",
            "audio/aac",
        ])),
        TYPES_FOR_EXTENSION | TYPES_FOR_UTI | TYPES_FOR_MIME_TYPE if !specifier.is_null() && specifier_size >= 8 => {
            let text_id = unsafe { *(specifier as *const Id) };
            let text = string::get(text_id).to_ascii_lowercase();
            let matched: &[u32] = if text.contains("wav") {
                &[WAVE_TYPE]
            } else if text.contains("caf") || text.contains("coreaudio") {
                &[CAF_TYPE]
            } else if text.contains("aifc") {
                &[AIFC_TYPE]
            } else if text.contains("aif") {
                &[AIFF_TYPE]
            } else if text.contains("mp3") || text.contains("mpeg") {
                &[MP3_TYPE]
            } else if text.contains("m4a") {
                &[APPLE_MPEG4_TYPE]
            } else if text.contains("mp4") {
                &[MP4_TYPE]
            } else if text.contains("aac") || text.contains("adts") {
                &[ADTS_TYPE]
            } else {
                &[]
            };
            Some(matched.iter().flat_map(|tag| tag.to_ne_bytes()).collect())
        }
        _ => None,
    }
}
