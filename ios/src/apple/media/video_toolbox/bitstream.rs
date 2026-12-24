//! H.264 and HEVC bitstream helpers: `avcC`/`hvcC` records, Annex-B conversion, and SPS sizes.
//!
//! Used by `super::{decoder, format_description, mediacodec, mp4_video}` to turn container
//! metadata and length-prefixed samples into what a decoder reads. Uses nothing outside `std`.
//!
//! Main parts, in order: NAL constants, configuration record parsers and builders, Annex-B
//! conversion, SPS dimension parsers, and private bit-reading helpers.

pub const ANNEXB_START_CODE: [u8; 4] = [0, 0, 0, 1];

const H264_NAL_TYPE_SLICE: u8 = 1;
const H264_NAL_TYPE_IDR: u8 = 5;
const H264_NAL_TYPE_SPS: u8 = 7;
const H264_NAL_TYPE_PPS: u8 = 8;
const HEVC_NAL_TYPE_VPS: u8 = 32;
const HEVC_NAL_TYPE_SPS: u8 = 33;
const HEVC_NAL_TYPE_PPS: u8 = 34;
const DEFAULT_NAL_LENGTH_SIZE: usize = 4;

/// Parses an ISO 14496-15 `avcC` configuration record into `(nal_length_size, parameter_sets)`.
pub fn parse_avcc(bytes: &[u8]) -> Option<(usize, Vec<Vec<u8>>)> {
    if bytes.len() < 7 {
        return None;
    }
    let nal_length_size = ((bytes[4] & 0x03) + 1) as usize;
    let sps_count = (bytes[5] & 0x1F) as usize;
    let mut offset = 6usize;
    let mut parameter_sets = Vec::new();
    for _ in 0..sps_count {
        let length = read_be_u16(bytes, offset)? as usize;
        offset += 2;
        parameter_sets.push(bytes.get(offset..offset + length)?.to_vec());
        offset += length;
    }
    let pps_count = *bytes.get(offset)? as usize;
    offset += 1;
    for _ in 0..pps_count {
        let length = read_be_u16(bytes, offset)? as usize;
        offset += 2;
        parameter_sets.push(bytes.get(offset..offset + length)?.to_vec());
        offset += length;
    }
    Some((nal_length_size, parameter_sets))
}

/// Parses an ISO 14496-15 `hvcC` configuration record into `(nal_length_size, parameter_sets)`.
pub fn parse_hvcc(bytes: &[u8]) -> Option<(usize, Vec<Vec<u8>>)> {
    if bytes.len() < 23 {
        return None;
    }
    let nal_length_size = ((bytes[21] & 0x03) + 1) as usize;
    let array_count = bytes[22] as usize;
    let mut offset = 23usize;
    let mut parameter_sets = Vec::new();
    for _ in 0..array_count {
        if offset + 3 > bytes.len() {
            break;
        }
        offset += 1;
        let nal_count = read_be_u16(bytes, offset)? as usize;
        offset += 2;
        for _ in 0..nal_count {
            let length = read_be_u16(bytes, offset)? as usize;
            offset += 2;
            parameter_sets.push(bytes.get(offset..offset + length)?.to_vec());
            offset += length;
        }
    }
    Some((nal_length_size, parameter_sets))
}

/// Builds a minimal ISO 14496-15 `avcC` configuration box payload from H.264 parameter sets.
pub fn build_avcc(nal_length_size: usize, parameter_sets: &[Vec<u8>]) -> Vec<u8> {
    let sps_list: Vec<&Vec<u8>> = parameter_sets
        .iter()
        .filter(|set| set.first().copied().unwrap_or(0) & 0x1F == H264_NAL_TYPE_SPS)
        .collect();
    let pps_list: Vec<&Vec<u8>> = parameter_sets
        .iter()
        .filter(|set| set.first().copied().unwrap_or(0) & 0x1F == H264_NAL_TYPE_PPS)
        .collect();
    let profile = sps_list.first().and_then(|set| set.get(1).copied()).unwrap_or(0x42);
    let compat = sps_list.first().and_then(|set| set.get(2).copied()).unwrap_or(0x00);
    let level = sps_list.first().and_then(|set| set.get(3).copied()).unwrap_or(0x1E);
    let length_minus_one = nal_length_size.clamp(1, 4).saturating_sub(1) as u8;
    let mut output = vec![
        1,
        profile,
        compat,
        level,
        0xFC | length_minus_one,
        0xE0 | (sps_list.len().min(31) as u8),
    ];
    for sps in sps_list.iter().take(31) {
        output.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        output.extend_from_slice(sps);
    }
    output.push(pps_list.len().min(255) as u8);
    for pps in pps_list.iter().take(255) {
        output.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        output.extend_from_slice(pps);
    }
    output
}

/// Builds a minimal ISO 14496-15 `hvcC` configuration box payload from HEVC parameter sets.
pub fn build_hvcc(nal_length_size: usize, parameter_sets: &[Vec<u8>]) -> Vec<u8> {
    let length_minus_one = nal_length_size.clamp(1, 4).saturating_sub(1) as u8;
    let mut groups: Vec<(u8, Vec<&Vec<u8>>)> = Vec::new();
    for target_type in [HEVC_NAL_TYPE_VPS, HEVC_NAL_TYPE_SPS, HEVC_NAL_TYPE_PPS] {
        let matching: Vec<&Vec<u8>> = parameter_sets
            .iter()
            .filter(|set| ((set.first().copied().unwrap_or(0) >> 1) & 0x3F) == target_type)
            .collect();
        if !matching.is_empty() {
            groups.push((target_type, matching));
        }
    }
    let mut output = vec![0u8; 23];
    output[0] = 1;
    output[13] = 0xF0;
    output[15] = 0xFC;
    output[16] = 0xFC | 1;
    output[17] = 0xF8;
    output[18] = 0xF8;
    output[21] = 0x0C | length_minus_one;
    output[22] = groups.len() as u8;
    for (nal_type, items) in groups {
        output.push(0x80 | (nal_type & 0x3F));
        output.extend_from_slice(&(items.len() as u16).to_be_bytes());
        for item in items {
            output.extend_from_slice(&(item.len() as u16).to_be_bytes());
            output.extend_from_slice(item);
        }
    }
    output
}

/// Converts raw parameter-set NAL units (without start codes) into an Annex-B byte stream.
pub fn parameter_sets_to_annexb(parameter_sets: &[Vec<u8>]) -> Vec<u8> {
    let mut output = Vec::new();
    for parameter_set in parameter_sets {
        if parameter_set.is_empty() {
            continue;
        }
        output.extend_from_slice(&ANNEXB_START_CODE);
        output.extend_from_slice(parameter_set);
    }
    output
}

/// Converts an AVCC/HVCC length-prefixed packet or an Annex-B packet into Annex-B bytes.
pub fn packet_to_annexb(data: &[u8], nal_length_size: usize) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let length_width = if nal_length_size == 0 {
        if starts_with_annexb(data) {
            return data.to_vec();
        }
        DEFAULT_NAL_LENGTH_SIZE
    } else {
        nal_length_size
    };
    if let Some(converted) = convert_length_prefixed(data, length_width) {
        return converted;
    }
    if starts_with_annexb(data) {
        return data.to_vec();
    }
    let mut fallback = Vec::with_capacity(ANNEXB_START_CODE.len() + data.len());
    fallback.extend_from_slice(&ANNEXB_START_CODE);
    fallback.extend_from_slice(data);
    fallback
}

/// Reports whether an H.264 Annex-B access unit holds a coded slice, so it yields a picture.
pub fn holds_h264_picture(annexb: &[u8]) -> bool {
    annexb.windows(4).any(|window| {
        let is_start = window[..3] == [0, 0, 1];
        is_start && (H264_NAL_TYPE_SLICE..=H264_NAL_TYPE_IDR).contains(&(window[3] & 0x1F))
    })
}

/// Extracts `(width, height)` in pixels from an H.264 SPS NAL unit (excluding start code).
pub fn parse_h264_sps_dimensions(sps: &[u8]) -> Option<(u32, u32)> {
    if sps.len() < 4 || (sps[0] & 0x1F) != H264_NAL_TYPE_SPS {
        return None;
    }
    let rbsp = strip_emulation_prevention(&sps[1..]);
    let mut reader = BitReader::new(&rbsp);
    let profile_idc = reader.read_bits(8)?;
    let _constraint_flags = reader.read_bits(8)?;
    let _level_idc = reader.read_bits(8)?;
    let _sps_id = reader.read_ue()?;
    let mut chroma_format_idc = 1u32;
    let mut separate_colour_plane = 0u32;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = reader.read_ue()?;
        if chroma_format_idc == 3 {
            separate_colour_plane = reader.read_bits(1)?;
        }
        let _luma_depth = reader.read_ue()?;
        let _chroma_depth = reader.read_ue()?;
        let _qpprime_flag = reader.read_bits(1)?;
        if reader.read_bits(1)? != 0 {
            let matrix_count = if chroma_format_idc != 3 { 8 } else { 12 };
            for i in 0..matrix_count {
                if reader.read_bits(1)? != 0 {
                    skip_scaling_list(&mut reader, if i < 6 { 16 } else { 64 })?;
                }
            }
        }
    }
    let _max_frame_number = reader.read_ue()?;
    let order_count_type = reader.read_ue()?;
    if order_count_type == 0 {
        let _max_order_count = reader.read_ue()?;
    } else if order_count_type == 1 {
        let _delta_always_zero = reader.read_bits(1)?;
        let _offset_non_ref = reader.read_se()?;
        let _offset_top_bottom = reader.read_se()?;
        let cycle_length = reader.read_ue()?;
        for _ in 0..cycle_length.min(256) {
            let _offset = reader.read_se()?;
        }
    }
    let _max_reference_frames = reader.read_ue()?;
    let _gaps_allowed = reader.read_bits(1)?;
    let macroblock_width_minus_one = reader.read_ue()?;
    let macroblock_height_minus_one = reader.read_ue()?;
    let frame_mbs_only = reader.read_bits(1)?;
    if frame_mbs_only == 0 {
        let _adaptive_frame_field = reader.read_bits(1)?;
    }
    let _direct_inference = reader.read_bits(1)?;
    let (crop_left, crop_right, crop_top, crop_bottom) = if reader.read_bits(1)? != 0 {
        (
            reader.read_ue()?,
            reader.read_ue()?,
            reader.read_ue()?,
            reader.read_ue()?,
        )
    } else {
        (0, 0, 0, 0)
    };
    let (crop_unit_x, crop_unit_y) = if separate_colour_plane == 1 || chroma_format_idc == 0 {
        (1, 2 - frame_mbs_only)
    } else {
        let sub_width = if chroma_format_idc == 3 { 1 } else { 2 };
        let sub_height = if chroma_format_idc == 1 { 2 } else { 1 };
        (sub_width, sub_height * (2 - frame_mbs_only))
    };
    let coded_width = (macroblock_width_minus_one + 1).checked_mul(16)?;
    let coded_height = (macroblock_height_minus_one + 1)
        .checked_mul(16)?
        .checked_mul(2 - frame_mbs_only)?;
    let width = coded_width.saturating_sub(crop_left.saturating_add(crop_right).saturating_mul(crop_unit_x));
    let height = coded_height.saturating_sub(crop_top.saturating_add(crop_bottom).saturating_mul(crop_unit_y));
    (width > 0 && height > 0).then_some((width, height))
}

/// Extracts `(width, height)` in pixels from an HEVC SPS NAL unit (excluding start code).
pub fn parse_hevc_sps_dimensions(sps: &[u8]) -> Option<(u32, u32)> {
    if sps.len() < 6 || ((sps[0] >> 1) & 0x3F) != HEVC_NAL_TYPE_SPS {
        return None;
    }
    let rbsp = strip_emulation_prevention(&sps[2..]);
    let mut reader = BitReader::new(&rbsp);
    let _vps_id = reader.read_bits(4)?;
    let max_sub_layers_minus_one = reader.read_bits(3)? as usize;
    let _temporal_nesting = reader.read_bits(1)?;
    skip_hevc_profile_tier_level(&mut reader, max_sub_layers_minus_one)?;
    let _sps_id = reader.read_ue()?;
    let chroma_format_idc = reader.read_ue()?;
    if chroma_format_idc == 3 {
        let _separate_colour_plane = reader.read_bits(1)?;
    }
    let coded_width = reader.read_ue()?;
    let coded_height = reader.read_ue()?;
    let (crop_left, crop_right, crop_top, crop_bottom) = if reader.read_bits(1)? != 0 {
        (
            reader.read_ue()?,
            reader.read_ue()?,
            reader.read_ue()?,
            reader.read_ue()?,
        )
    } else {
        (0, 0, 0, 0)
    };
    let sub_width = if chroma_format_idc == 1 || chroma_format_idc == 2 {
        2
    } else {
        1
    };
    let sub_height = if chroma_format_idc == 1 { 2 } else { 1 };
    let width = coded_width.saturating_sub(crop_left.saturating_add(crop_right).saturating_mul(sub_width));
    let height = coded_height.saturating_sub(crop_top.saturating_add(crop_bottom).saturating_mul(sub_height));
    (width > 0 && height > 0).then_some((width, height))
}

fn starts_with_annexb(data: &[u8]) -> bool {
    data.starts_with(&[0, 0, 0, 1]) || data.starts_with(&[0, 0, 1])
}

fn convert_length_prefixed(data: &[u8], length_width: usize) -> Option<Vec<u8>> {
    if !matches!(length_width, 1 | 2 | 4) || data.len() <= length_width {
        return None;
    }
    let mut offset = 0usize;
    let mut output = Vec::with_capacity(data.len() + 16);
    while offset < data.len() {
        if offset + length_width > data.len() {
            return None;
        }
        let nal_length = match length_width {
            1 => data[offset] as usize,
            2 => u16::from_be_bytes([data[offset], data[offset + 1]]) as usize,
            4 => u32::from_be_bytes([data[offset], data[offset + 1], data[offset + 2], data[offset + 3]]) as usize,
            _ => return None,
        };
        offset += length_width;
        if offset.checked_add(nal_length)? > data.len() {
            return None;
        }
        // A zero-length unit is padding and has nothing to hand to the decoder.
        if nal_length == 0 {
            continue;
        }
        output.extend_from_slice(&ANNEXB_START_CODE);
        output.extend_from_slice(&data[offset..offset + nal_length]);
        offset += nal_length;
    }
    Some(output)
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn strip_emulation_prevention(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len());
    let mut zero_run = 0usize;
    for &byte in bytes {
        if zero_run >= 2 && byte == 3 {
            zero_run = 0;
            continue;
        }
        output.push(byte);
        if byte == 0 {
            zero_run += 1;
        } else {
            zero_run = 0;
        }
    }
    output
}

struct BitReader<'a> {
    bytes: &'a [u8],
    bit_offset: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, bit_offset: 0 }
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        let mut result = 0u32;
        for _ in 0..count {
            let byte_index = self.bit_offset / 8;
            let bit_index = 7 - (self.bit_offset % 8);
            let byte = *self.bytes.get(byte_index)?;
            result = (result << 1) | u32::from((byte >> bit_index) & 1);
            self.bit_offset += 1;
        }
        Some(result)
    }

    fn read_ue(&mut self) -> Option<u32> {
        let mut leading_zeros = 0usize;
        while self.read_bits(1)? == 0 {
            leading_zeros += 1;
            if leading_zeros > 31 {
                return None;
            }
        }
        if leading_zeros == 0 {
            return Some(0);
        }
        let suffix = self.read_bits(leading_zeros)?;
        Some(((1u32 << leading_zeros) - 1).saturating_add(suffix))
    }

    fn read_se(&mut self) -> Option<i32> {
        let code = self.read_ue()?;
        let magnitude = code.div_ceil(2) as i32;
        Some(if code & 1 == 1 { magnitude } else { -magnitude })
    }
}

fn skip_scaling_list(reader: &mut BitReader<'_>, size: usize) -> Option<()> {
    let mut last_scale = 8i32;
    let mut next_scale = 8i32;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = reader.read_se()?;
            // A damaged record can hold any delta, so the sum must not overflow.
            next_scale = last_scale.wrapping_add(delta).rem_euclid(256);
        }
        last_scale = if next_scale == 0 { last_scale } else { next_scale };
    }
    Some(())
}

fn skip_hevc_profile_tier_level(reader: &mut BitReader<'_>, max_sub_layers_minus_one: usize) -> Option<()> {
    // General profile_space (2) + tier (1) + profile_idc (5) + compatibility (32) + constraints (48) + level (8) = 96 bits.
    for _ in 0..12 {
        reader.read_bits(8)?;
    }
    let mut sub_layer_profile = [false; 8];
    let mut sub_layer_level = [false; 8];
    for i in 0..max_sub_layers_minus_one.min(8) {
        sub_layer_profile[i] = reader.read_bits(1)? != 0;
        sub_layer_level[i] = reader.read_bits(1)? != 0;
    }
    if max_sub_layers_minus_one > 0 {
        for _ in max_sub_layers_minus_one..8 {
            reader.read_bits(2)?;
        }
    }
    for i in 0..max_sub_layers_minus_one.min(8) {
        if sub_layer_profile[i] {
            for _ in 0..11 {
                reader.read_bits(8)?;
            }
        }
        if sub_layer_level[i] {
            reader.read_bits(8)?;
        }
    }
    Some(())
}
