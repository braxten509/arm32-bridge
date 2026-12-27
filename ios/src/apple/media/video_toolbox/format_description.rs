//! CoreMedia video `CMFormatDescription` creation, parameter-set, and extension C APIs.
//!
//! Used by `super::{mod, mp4_video, session}` to build and inspect H.264 and HEVC
//! `CMVideoFormatDescription` objects without duplicating symbols already registered by
//! `crate::apple::media::core_video`.
//!
//! Main parts, in order: CoreMedia status constants, `register`, shared `CodecConfig`
//! conversions, and C entry points for video format descriptions and extensions.

use super::bitstream::{
    build_avcc, build_hvcc, parse_avcc, parse_h264_sps_dimensions, parse_hevc_sps_dimensions, parse_hvcc,
};
use super::decoder::{codec_from_fourcc, CodecConfig, VideoCodec, CODEC_H264, CODEC_HEVC};
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::core_video::{make_video_description_part, with_part_ref, VideoDescription};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;
use std::sync::Arc;

const FORMAT_INVALID_PARAMETER: i32 = -12710;
const FORMAT_VALUE_NOT_AVAILABLE: i32 = -12718;
const DEFAULT_NAL_LENGTH_SIZE: usize = 4;

/// Registers `CMVideoFormatDescription*` and `CMFormatDescription*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CMVideoFormatDescriptionCreate", video_description_create as usize);
    registry.function(
        "CMVideoFormatDescriptionCreateFromH264ParameterSets",
        video_description_from_h264_parameter_sets as usize,
    );
    registry.function(
        "CMVideoFormatDescriptionCreateFromHEVCParameterSets",
        video_description_from_hevc_parameter_sets as usize,
    );
    registry.function(
        "CMVideoFormatDescriptionGetH264ParameterSetAtIndex",
        video_description_get_h264_parameter_set as usize,
    );
    registry.function(
        "CMVideoFormatDescriptionGetHEVCParameterSetAtIndex",
        video_description_get_hevc_parameter_set as usize,
    );
    registry.function(
        "CMFormatDescriptionGetMediaSubType",
        format_description_media_subtype as usize,
    );
    registry.function(
        "CMFormatDescriptionGetExtensions",
        format_description_extensions as usize,
    );
    registry.function("CMFormatDescriptionGetExtension", format_description_extension as usize);
}

/// Builds a `CodecConfig` from a CoreMedia video `CMFormatDescription`.
pub(crate) fn codec_config_from_description(description: Id) -> Option<CodecConfig> {
    with_part_ref(description, |part| {
        if let Some(video) = &part.video {
            let codec = codec_from_fourcc(video.codec)?;
            return Some(CodecConfig {
                codec,
                width: video.width,
                height: video.height,
                nal_length_size: video.nal_length_size,
                parameter_sets: (*video.parameter_sets).clone(),
            });
        }
        let codec = codec_from_fourcc(part.media_subtype)?;
        Some(CodecConfig {
            codec,
            width: part.width,
            height: part.height,
            nal_length_size: DEFAULT_NAL_LENGTH_SIZE,
            parameter_sets: Vec::new(),
        })
    })
    .flatten()
}

/// Creates a `+1` retained `CMVideoFormatDescription` from a decoded `CodecConfig` and FourCC.
pub(crate) fn make_format_description_for_config(codec_fourcc: u32, config: &CodecConfig) -> Id {
    let extensions = build_atom_extensions(config.codec, config.nal_length_size, &config.parameter_sets);
    let video = VideoDescription {
        codec: codec_fourcc,
        width: config.width,
        height: config.height,
        parameter_sets: Arc::new(config.parameter_sets.clone()),
        nal_length_size: config.nal_length_size,
    };
    let description = make_video_description_part(video, extensions);
    if extensions != 0 {
        counted::release(extensions);
    }
    description
}

fn extract_parameter_sets_from_extensions(codec_type: u32, extensions: Id) -> (usize, Vec<Vec<u8>>) {
    if extensions == 0 {
        return (DEFAULT_NAL_LENGTH_SIZE, Vec::new());
    }
    let atoms_key = string::make("SampleDescriptionExtensionAtoms");
    let atoms = runtime::send(extensions, "objectForKey:", &[atoms_key]);
    if atoms == 0 {
        return (DEFAULT_NAL_LENGTH_SIZE, Vec::new());
    }
    match codec_from_fourcc(codec_type) {
        Some(VideoCodec::H264) => {
            let atom = runtime::send(atoms, "objectForKey:", &[string::make("avcC")]);
            if atom != 0 && data::is_data(atom) {
                if let Some(parsed) = parse_avcc(&data::bytes(atom)) {
                    return parsed;
                }
            }
        }
        Some(VideoCodec::Hevc) => {
            let atom = runtime::send(atoms, "objectForKey:", &[string::make("hvcC")]);
            if atom != 0 && data::is_data(atom) {
                if let Some(parsed) = parse_hvcc(&data::bytes(atom)) {
                    return parsed;
                }
            }
        }
        None => {}
    }
    (DEFAULT_NAL_LENGTH_SIZE, Vec::new())
}

fn build_atom_extensions(codec: VideoCodec, nal_length_size: usize, parameter_sets: &[Vec<u8>]) -> Id {
    if parameter_sets.is_empty() {
        return 0;
    }
    let (atom_name, atom_bytes) = match codec {
        VideoCodec::H264 => ("avcC", build_avcc(nal_length_size, parameter_sets)),
        VideoCodec::Hevc => ("hvcC", build_hvcc(nal_length_size, parameter_sets)),
    };
    let atom_data = data::make(&atom_bytes);
    let atoms_dictionary = collections::dictionary_from(&[(string::hand_out(atom_name), atom_data)]);
    counted::release(atom_data);
    collections::dictionary_from(&[(
        string::hand_out("SampleDescriptionExtensionAtoms"),
        crate::apple::shared::counted::autorelease(atoms_dictionary),
    )])
}

fn read_parameter_set_slices(count: usize, pointers: *const *const u8, sizes: *const usize) -> Option<Vec<Vec<u8>>> {
    if count == 0 || pointers.is_null() || sizes.is_null() {
        return None;
    }
    let mut sets = Vec::with_capacity(count);
    for i in 0..count {
        let pointer = unsafe { *pointers.add(i) };
        let length = unsafe { *sizes.add(i) };
        if pointer.is_null() || length == 0 {
            return None;
        }
        sets.push(unsafe { std::slice::from_raw_parts(pointer, length) }.to_vec());
    }
    Some(sets)
}

extern "C" fn video_description_create(
    _allocator: usize,
    codec_type: u32,
    width: i32,
    height: i32,
    extensions: Id,
    format_description_out: *mut Id,
) -> i32 {
    if format_description_out.is_null() || width < 0 || height < 0 {
        return FORMAT_INVALID_PARAMETER;
    }
    unsafe { *format_description_out = 0 };
    let (nal_length_size, parameter_sets) = extract_parameter_sets_from_extensions(codec_type, extensions);
    let mut resolved_width = width as u32;
    let mut resolved_height = height as u32;
    if resolved_width == 0 || resolved_height == 0 {
        let parsed_dimensions = match codec_from_fourcc(codec_type) {
            Some(VideoCodec::H264) => parameter_sets.iter().find_map(|set| parse_h264_sps_dimensions(set)),
            Some(VideoCodec::Hevc) => parameter_sets.iter().find_map(|set| parse_hevc_sps_dimensions(set)),
            None => None,
        };
        if let Some((sps_width, sps_height)) = parsed_dimensions {
            resolved_width = sps_width;
            resolved_height = sps_height;
        }
    }
    let video = VideoDescription {
        codec: codec_type,
        width: resolved_width,
        height: resolved_height,
        parameter_sets: Arc::new(parameter_sets),
        nal_length_size,
    };
    let description = make_video_description_part(video, extensions);
    unsafe { *format_description_out = description };
    0
}

extern "C" fn video_description_from_h264_parameter_sets(
    _allocator: usize,
    parameter_set_count: usize,
    parameter_set_pointers: *const *const u8,
    parameter_set_sizes: *const usize,
    nal_unit_header_length: i32,
    format_description_out: *mut Id,
) -> i32 {
    if format_description_out.is_null() || !matches!(nal_unit_header_length, 1 | 2 | 4) {
        return FORMAT_INVALID_PARAMETER;
    }
    unsafe { *format_description_out = 0 };
    let Some(parameter_sets) =
        read_parameter_set_slices(parameter_set_count, parameter_set_pointers, parameter_set_sizes)
    else {
        return FORMAT_INVALID_PARAMETER;
    };
    let (width, height) = parameter_sets
        .iter()
        .find_map(|set| parse_h264_sps_dimensions(set))
        .unwrap_or((0, 0));
    let extensions = build_atom_extensions(VideoCodec::H264, nal_unit_header_length as usize, &parameter_sets);
    let video = VideoDescription {
        codec: CODEC_H264,
        width,
        height,
        parameter_sets: Arc::new(parameter_sets),
        nal_length_size: nal_unit_header_length as usize,
    };
    let description = make_video_description_part(video, extensions);
    if extensions != 0 {
        counted::release(extensions);
    }
    unsafe { *format_description_out = description };
    0
}

extern "C" fn video_description_from_hevc_parameter_sets(
    _allocator: usize,
    parameter_set_count: usize,
    parameter_set_pointers: *const *const u8,
    parameter_set_sizes: *const usize,
    nal_unit_header_length: i32,
    extensions: Id,
    format_description_out: *mut Id,
) -> i32 {
    if format_description_out.is_null() || !matches!(nal_unit_header_length, 1 | 2 | 4) {
        return FORMAT_INVALID_PARAMETER;
    }
    unsafe { *format_description_out = 0 };
    let Some(parameter_sets) =
        read_parameter_set_slices(parameter_set_count, parameter_set_pointers, parameter_set_sizes)
    else {
        return FORMAT_INVALID_PARAMETER;
    };
    let (width, height) = parameter_sets
        .iter()
        .find_map(|set| parse_hevc_sps_dimensions(set))
        .unwrap_or((0, 0));
    let built_extensions = if extensions != 0 {
        0
    } else {
        build_atom_extensions(VideoCodec::Hevc, nal_unit_header_length as usize, &parameter_sets)
    };
    let chosen_extensions = if extensions != 0 { extensions } else { built_extensions };
    let video = VideoDescription {
        codec: CODEC_HEVC,
        width,
        height,
        parameter_sets: Arc::new(parameter_sets),
        nal_length_size: nal_unit_header_length as usize,
    };
    let description = make_video_description_part(video, chosen_extensions);
    if built_extensions != 0 {
        counted::release(built_extensions);
    }
    unsafe { *format_description_out = description };
    0
}

fn read_parameter_set_at_index(
    video_description: Id,
    expected_codec: VideoCodec,
    parameter_set_index: usize,
    pointer_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    nal_length_out: *mut i32,
) -> i32 {
    let Some(video) = with_part_ref(video_description, |part| part.video.clone()).flatten() else {
        return FORMAT_INVALID_PARAMETER;
    };
    if codec_from_fourcc(video.codec) != Some(expected_codec) {
        return FORMAT_VALUE_NOT_AVAILABLE;
    }
    if !count_out.is_null() {
        unsafe { *count_out = video.parameter_sets.len() };
    }
    if !nal_length_out.is_null() {
        unsafe { *nal_length_out = video.nal_length_size as i32 };
    }
    if pointer_out.is_null() && size_out.is_null() {
        return 0;
    }
    let Some(parameter_set) = video.parameter_sets.get(parameter_set_index) else {
        return FORMAT_INVALID_PARAMETER;
    };
    if !pointer_out.is_null() {
        unsafe { *pointer_out = parameter_set.as_ptr() };
    }
    if !size_out.is_null() {
        unsafe { *size_out = parameter_set.len() };
    }
    0
}

extern "C" fn video_description_get_h264_parameter_set(
    video_description: Id,
    parameter_set_index: usize,
    pointer_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    nal_length_out: *mut i32,
) -> i32 {
    read_parameter_set_at_index(
        video_description,
        VideoCodec::H264,
        parameter_set_index,
        pointer_out,
        size_out,
        count_out,
        nal_length_out,
    )
}

extern "C" fn video_description_get_hevc_parameter_set(
    video_description: Id,
    parameter_set_index: usize,
    pointer_out: *mut *const u8,
    size_out: *mut usize,
    count_out: *mut usize,
    nal_length_out: *mut i32,
) -> i32 {
    read_parameter_set_at_index(
        video_description,
        VideoCodec::Hevc,
        parameter_set_index,
        pointer_out,
        size_out,
        count_out,
        nal_length_out,
    )
}

extern "C" fn format_description_media_subtype(description: Id) -> u32 {
    with_part_ref(description, |part| part.media_subtype).unwrap_or(0)
}

extern "C" fn format_description_extensions(description: Id) -> Id {
    with_part_ref(description, |part| part.extensions).unwrap_or(0)
}

extern "C" fn format_description_extension(description: Id, extension_key: Id) -> Id {
    if extension_key == 0 {
        return 0;
    }
    let extensions = format_description_extensions(description);
    if extensions == 0 {
        return 0;
    }
    runtime::send(extensions, "objectForKey:", &[extension_key])
}
