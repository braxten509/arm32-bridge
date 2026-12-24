//! Android NDK `AMediaCodec` hardware H.264 and HEVC video decoding.
//!
//! Used by `super::decoder` on Android devices to decode H.264 (`video/avc`) and HEVC
//! (`video/hevc`) bitstreams with the phone's own decoder, through `super::mediacodec_api`.
//! On other builds this module is only a capability probe returning `false`.
//!
//! Main parts, in order: constants, `MediaCodecDecoder` lifecycle and packet decoding,
//! output-format parsing and YUV extraction, and platform capability checks.

#[cfg(target_os = "android")]
use super::bitstream::{parameter_sets_to_annexb, ANNEXB_START_CODE};
#[cfg(target_os = "android")]
use super::decoder::{CodecConfig, VideoCodec};
#[cfg(target_os = "android")]
use super::mediacodec_api::{load_api, MediaCodecBufferInfo, MediaNdkApi};
#[cfg(target_os = "android")]
use super::yuv::{ColorMatrix, DecodedFrame, DecodedPlanes};
#[cfg(target_os = "android")]
use std::ffi::c_void;
#[cfg(target_os = "android")]
use std::ptr::null_mut;
#[cfg(target_os = "android")]
use std::sync::OnceLock;

#[cfg(target_os = "android")]
const MEDIA_OK: i32 = 0;
#[cfg(target_os = "android")]
const INFO_OUTPUT_BUFFERS_CHANGED: isize = -3;
#[cfg(target_os = "android")]
const INFO_OUTPUT_FORMAT_CHANGED: isize = -2;
#[cfg(target_os = "android")]
const INFO_TRY_AGAIN_LATER: isize = -1;
#[cfg(target_os = "android")]
const BUFFER_FLAG_END_OF_STREAM: u32 = 4;
#[cfg(target_os = "android")]
const COLOR_FORMAT_YUV420_PLANAR: i32 = 19;
#[cfg(target_os = "android")]
const COLOR_FORMAT_YUV420_PACKED_PLANAR: i32 = 20;
#[cfg(target_os = "android")]
const COLOR_RANGE_FULL: i32 = 1;
#[cfg(target_os = "android")]
const COLOR_STANDARD_BT709: i32 = 1;
#[cfg(target_os = "android")]
const DEFAULT_DIMENSION: i32 = 16;
#[cfg(target_os = "android")]
const INPUT_TIMEOUT_US: i64 = 10_000;
#[cfg(target_os = "android")]
const INITIAL_OUTPUT_TIMEOUT_US: i64 = 5_000;
#[cfg(target_os = "android")]
const FLUSH_OUTPUT_TIMEOUT_US: i64 = 20_000;
#[cfg(target_os = "android")]
const DELAYED_OUTPUT_TIMEOUT_US: i64 = 10_000;
/// Empty polls in a row after which a drain gives up: longer for an end of stream.
#[cfg(target_os = "android")]
const DELAYED_EMPTY_POLLS: usize = 3;
#[cfg(target_os = "android")]
const FLUSH_EMPTY_POLLS: usize = 25;
#[cfg(target_os = "android")]
const MAX_DRAIN_POLLS: usize = 256;
/// The smallest input buffer asked for, so a large keyframe of a small picture still fits.
#[cfg(target_os = "android")]
const MIN_INPUT_BUFFER_BYTES: i32 = 1 << 20;
#[cfg(target_os = "android")]
const MAX_INPUT_RETRIES: usize = 32;
#[cfg(target_os = "android")]
const H264_NAL_TYPE_SPS: u8 = 7;
#[cfg(target_os = "android")]
const H264_NAL_TYPE_PPS: u8 = 8;

#[cfg(target_os = "android")]
static H264_AVAILABLE: OnceLock<bool> = OnceLock::new();
#[cfg(target_os = "android")]
static HEVC_AVAILABLE: OnceLock<bool> = OnceLock::new();

#[cfg(target_os = "android")]
#[derive(Clone, Copy, Debug)]
struct OutputFormatInfo {
    width: usize,
    height: usize,
    stride: usize,
    slice_height: usize,
    crop_left: usize,
    crop_top: usize,
    crop_width: usize,
    crop_height: usize,
    color_format: i32,
    full_range: bool,
    color_matrix: ColorMatrix,
}

/// Hardware-backed Android `AMediaCodec` video decoder for H.264 and HEVC bitstreams.
#[cfg(target_os = "android")]
pub struct MediaCodecDecoder {
    api: &'static MediaNdkApi,
    codec: *mut c_void,
    output_info: OutputFormatInfo,
    /// The visible size the container or parameter sets declare; 0 when unknown.
    declared_size: (usize, usize),
    parameter_sets_annexb: Vec<u8>,
    /// Set by a flush, which can drop the codec-specific data given at configuration.
    parameter_sets_needed: bool,
}

#[cfg(target_os = "android")]
unsafe impl Send for MediaCodecDecoder {}

#[cfg(target_os = "android")]
impl MediaCodecDecoder {
    /// Creates, configures, and starts an `AMediaCodec` decoder for `config`.
    pub fn new(config: &CodecConfig) -> Result<Self, String> {
        let api = load_api().ok_or_else(|| "libmediandk.so is not available".to_string())?;
        let mime = match config.codec {
            VideoCodec::H264 => c"video/avc",
            VideoCodec::Hevc => c"video/hevc",
        };
        let codec = unsafe { (api.create_decoder_by_type)(mime.as_ptr()) };
        if codec.is_null() {
            return Err(format!("AMediaCodec failed to create decoder for {:?}", config.codec));
        }
        let format = unsafe { (api.format_new)() };
        if format.is_null() {
            unsafe { (api.delete_codec)(codec) };
            return Err("AMediaFormat_new returned null".to_string());
        }

        let initial_width = (config.width as i32).max(DEFAULT_DIMENSION);
        let initial_height = (config.height as i32).max(DEFAULT_DIMENSION);
        unsafe {
            (api.format_set_string)(format, c"mime".as_ptr(), mime.as_ptr());
            (api.format_set_int32)(format, c"width".as_ptr(), initial_width);
            (api.format_set_int32)(format, c"height".as_ptr(), initial_height);
            let input_bytes = initial_width.saturating_mul(initial_height).max(MIN_INPUT_BUFFER_BYTES);
            (api.format_set_int32)(format, c"max-input-size".as_ptr(), input_bytes);
            attach_codec_specific_data(api, format, config);
        }

        let configure_status = unsafe { (api.configure)(codec, format, null_mut(), null_mut(), 0) };
        unsafe { (api.format_delete)(format) };
        if configure_status != MEDIA_OK {
            unsafe { (api.delete_codec)(codec) };
            return Err(format!("AMediaCodec_configure failed with status {configure_status}"));
        }
        let start_status = unsafe { (api.start)(codec) };
        if start_status != MEDIA_OK {
            unsafe { (api.delete_codec)(codec) };
            return Err(format!("AMediaCodec_start failed with status {start_status}"));
        }

        let width = initial_width as usize;
        let height = initial_height as usize;
        Ok(Self {
            api,
            codec,
            output_info: OutputFormatInfo {
                width,
                height,
                stride: width,
                slice_height: height,
                crop_left: 0,
                crop_top: 0,
                crop_width: width,
                crop_height: height,
                color_format: 0,
                full_range: false,
                color_matrix: DecodedFrame::default_matrix(width, height),
            },
            declared_size: (config.width as usize, config.height as usize),
            parameter_sets_annexb: parameter_sets_to_annexb(&config.parameter_sets),
            parameter_sets_needed: false,
        })
    }

    /// Feeds one Annex-B access unit and returns any immediately available decoded frames.
    pub fn decode_annexb(&mut self, annexb: &[u8], presentation_time_us: i64) -> Result<Vec<DecodedFrame>, String> {
        let mut frames = Vec::new();
        if annexb.is_empty() {
            return Ok(frames);
        }
        let with_parameter_sets;
        let input = if self.parameter_sets_needed {
            with_parameter_sets = [self.parameter_sets_annexb.as_slice(), annexb].concat();
            with_parameter_sets.as_slice()
        } else {
            annexb
        };
        let mut queued = false;
        for _ in 0..MAX_INPUT_RETRIES {
            let input_index = unsafe { (self.api.dequeue_input_buffer)(self.codec, INPUT_TIMEOUT_US) };
            if input_index >= 0 {
                let mut capacity = 0usize;
                let input_pointer =
                    unsafe { (self.api.get_input_buffer)(self.codec, input_index as usize, &mut capacity) };
                if input_pointer.is_null() || capacity < input.len() {
                    // Hand the buffer back empty, or the codec loses it for good.
                    let _ = unsafe { (self.api.queue_input_buffer)(self.codec, input_index as usize, 0, 0, 0, 0) };
                    return Err(format!(
                        "AMediaCodec input buffer too small ({capacity} < {})",
                        input.len()
                    ));
                }
                unsafe {
                    std::ptr::copy_nonoverlapping(input.as_ptr(), input_pointer, input.len());
                }
                let queue_status = unsafe {
                    (self.api.queue_input_buffer)(
                        self.codec,
                        input_index as usize,
                        0,
                        input.len(),
                        // Negative times survive the round trip through the unsigned argument.
                        presentation_time_us as u64,
                        0,
                    )
                };
                if queue_status != MEDIA_OK {
                    return Err(format!("AMediaCodec_queueInputBuffer failed ({queue_status})"));
                }
                queued = true;
                self.parameter_sets_needed = false;
                break;
            }
            self.drain_outputs(&mut frames, INITIAL_OUTPUT_TIMEOUT_US, 0)?;
        }
        if !queued {
            return Err("AMediaCodec timed out waiting for an input buffer".to_string());
        }
        self.drain_outputs(&mut frames, INITIAL_OUTPUT_TIMEOUT_US, 0)?;
        Ok(frames)
    }

    /// Collects frames the codec finishes on its own, without ending the stream.
    pub fn drain_delayed(&mut self) -> Result<Vec<DecodedFrame>, String> {
        let mut frames = Vec::new();
        self.drain_outputs(&mut frames, DELAYED_OUTPUT_TIMEOUT_US, DELAYED_EMPTY_POLLS)?;
        Ok(frames)
    }

    /// Signals end-of-stream, drains delayed frames, and flushes the codec for reuse.
    pub fn flush_frames(&mut self) -> Result<Vec<DecodedFrame>, String> {
        let mut frames = Vec::new();
        for _ in 0..MAX_INPUT_RETRIES {
            let input_index = unsafe { (self.api.dequeue_input_buffer)(self.codec, INPUT_TIMEOUT_US) };
            if input_index >= 0 {
                let _ = unsafe {
                    (self.api.queue_input_buffer)(self.codec, input_index as usize, 0, 0, 0, BUFFER_FLAG_END_OF_STREAM)
                };
                break;
            }
            self.drain_outputs(&mut frames, INITIAL_OUTPUT_TIMEOUT_US, 0)?;
        }
        self.drain_outputs(&mut frames, FLUSH_OUTPUT_TIMEOUT_US, FLUSH_EMPTY_POLLS)?;
        self.reset()?;
        Ok(frames)
    }

    /// Flushes queued input and output buffers for seeking.
    pub fn reset(&mut self) -> Result<(), String> {
        let status = unsafe { (self.api.flush)(self.codec) };
        if status != MEDIA_OK {
            return Err(format!("AMediaCodec_flush failed ({status})"));
        }
        self.parameter_sets_needed = true;
        Ok(())
    }

    /// Takes ready output, waiting through up to `empty_polls_allowed` empty polls in a row.
    ///
    /// Zero allowed empty polls returns as soon as nothing is ready; an end of stream stops it too.
    fn drain_outputs(
        &mut self,
        frames: &mut Vec<DecodedFrame>,
        timeout_us: i64,
        empty_polls_allowed: usize,
    ) -> Result<(), String> {
        let mut empty_polls = 0;
        for _ in 0..MAX_DRAIN_POLLS {
            let mut buffer_info = MediaCodecBufferInfo::default();
            let output_index = unsafe { (self.api.dequeue_output_buffer)(self.codec, &mut buffer_info, timeout_us) };
            if output_index == INFO_OUTPUT_FORMAT_CHANGED {
                self.refresh_output_format();
                continue;
            }
            if output_index == INFO_OUTPUT_BUFFERS_CHANGED {
                continue;
            }
            if output_index == INFO_TRY_AGAIN_LATER {
                empty_polls += 1;
                if empty_polls > empty_polls_allowed {
                    break;
                }
                continue;
            }
            if output_index < 0 {
                return Err(format!("AMediaCodec_dequeueOutputBuffer failed ({output_index})"));
            }
            empty_polls = 0;
            let end_of_stream = buffer_info.flags & BUFFER_FLAG_END_OF_STREAM != 0;
            if buffer_info.size > 0 {
                if let Some(frame) = self.copy_output_frame(output_index as usize, &buffer_info) {
                    frames.push(frame);
                }
            }
            let _ = unsafe { (self.api.release_output_buffer)(self.codec, output_index as usize, false) };
            if end_of_stream {
                break;
            }
        }
        Ok(())
    }

    fn refresh_output_format(&mut self) {
        let format = unsafe { (self.api.get_output_format)(self.codec) };
        if format.is_null() {
            return;
        }
        let read_i32 = |key: &std::ffi::CStr| -> Option<i32> {
            let mut value = 0i32;
            let found = unsafe { (self.api.format_get_int32)(format, key.as_ptr(), &mut value) };
            found.then_some(value)
        };
        let width = read_i32(c"width").unwrap_or(self.output_info.width as i32).max(1) as usize;
        let height = read_i32(c"height").unwrap_or(self.output_info.height as i32).max(1) as usize;
        let stride = read_i32(c"stride").filter(|&value| value > 0).unwrap_or(width as i32) as usize;
        let slice_height = read_i32(c"slice-height")
            .filter(|&value| value > 0)
            .unwrap_or(height as i32) as usize;
        let color_format = read_i32(c"color-format").unwrap_or(self.output_info.color_format);
        let mut edges = [
            read_i32(c"crop-left"),
            read_i32(c"crop-top"),
            read_i32(c"crop-right"),
            read_i32(c"crop-bottom"),
        ];
        if let Some(get_rect) = self.api.format_get_rect {
            let [mut left, mut top, mut right, mut bottom] = [0i32; 4];
            let found = unsafe { get_rect(format, c"crop".as_ptr(), &mut left, &mut top, &mut right, &mut bottom) };
            if found {
                edges = [Some(left), Some(top), Some(right), Some(bottom)];
            }
        }
        let [left, top, right, bottom] = edges;
        let (crop_left, crop_width) = crop_span(left, right, width, self.declared_size.0);
        let (crop_top, crop_height) = crop_span(top, bottom, height, self.declared_size.1);
        let full_range = read_i32(c"color-range").is_some_and(|range| range == COLOR_RANGE_FULL);
        let color_matrix = match read_i32(c"color-standard") {
            Some(COLOR_STANDARD_BT709) => ColorMatrix::Bt709,
            Some(_) => ColorMatrix::Bt601,
            None => DecodedFrame::default_matrix(crop_width, crop_height),
        };
        unsafe { (self.api.format_delete)(format) };
        self.output_info = OutputFormatInfo {
            width,
            height,
            stride: stride.max(width),
            slice_height: slice_height.max(height),
            crop_left,
            crop_top,
            crop_width,
            crop_height,
            color_format,
            full_range,
            color_matrix,
        };
    }

    fn copy_output_frame(&self, index: usize, buffer_info: &MediaCodecBufferInfo) -> Option<DecodedFrame> {
        let mut reported_size = 0usize;
        let output_pointer = unsafe { (self.api.get_output_buffer)(self.codec, index, &mut reported_size) };
        if output_pointer.is_null() {
            return None;
        }
        let info_size = buffer_info.size.max(0) as usize;
        let info_offset = buffer_info.offset.max(0) as usize;
        // On Android API <= 35, `reported_size` can be bogus and `info.offset` may be invalid.
        let (base_offset, total_bytes) = if reported_size >= info_offset.saturating_add(info_size) && info_size > 0 {
            (info_offset, info_size)
        } else if info_size > 0 {
            (0, info_size)
        } else if reported_size > 0 {
            (0, reported_size)
        } else {
            return None;
        };
        let bytes = unsafe { std::slice::from_raw_parts(output_pointer.add(base_offset), total_bytes) };
        let format = self.output_info;
        let width = format.crop_width;
        let height = format.crop_height;
        let chroma_width = width.div_ceil(2);
        let chroma_height = height.div_ceil(2);
        let plane_luma_bytes = format.stride.saturating_mul(format.slice_height);
        if plane_luma_bytes == 0 || bytes.len() < plane_luma_bytes {
            return None;
        }

        let mut luma = vec![0u8; width * height];
        for y in 0..height {
            let source_offset = (format.crop_top + y) * format.stride + format.crop_left;
            let available = bytes.len().saturating_sub(source_offset).min(width);
            if available > 0 {
                luma[y * width..y * width + available]
                    .copy_from_slice(&bytes[source_offset..source_offset + available]);
            }
        }

        let planar = matches!(
            format.color_format,
            COLOR_FORMAT_YUV420_PLANAR | COLOR_FORMAT_YUV420_PACKED_PLANAR
        );
        let planes = if planar {
            let chroma_stride = format.stride.div_ceil(2);
            let chroma_plane_bytes = chroma_stride * format.slice_height.div_ceil(2);
            let blue_start = plane_luma_bytes;
            let red_start = blue_start + chroma_plane_bytes;
            let mut chroma_blue = vec![128u8; chroma_width * chroma_height];
            let mut chroma_red = vec![128u8; chroma_width * chroma_height];
            let crop_chroma_top = format.crop_top / 2;
            let crop_chroma_left = format.crop_left / 2;
            for y in 0..chroma_height {
                let blue_offset = blue_start + (crop_chroma_top + y) * chroma_stride + crop_chroma_left;
                let blue_available = bytes.len().saturating_sub(blue_offset).min(chroma_width);
                if blue_available > 0 {
                    chroma_blue[y * chroma_width..y * chroma_width + blue_available]
                        .copy_from_slice(&bytes[blue_offset..blue_offset + blue_available]);
                }
                let red_offset = red_start + (crop_chroma_top + y) * chroma_stride + crop_chroma_left;
                let red_available = bytes.len().saturating_sub(red_offset).min(chroma_width);
                if red_available > 0 {
                    chroma_red[y * chroma_width..y * chroma_width + red_available]
                        .copy_from_slice(&bytes[red_offset..red_offset + red_available]);
                }
            }
            DecodedPlanes::Planar420 {
                luma,
                luma_stride: width,
                chroma_blue,
                chroma_blue_stride: chroma_width,
                chroma_red,
                chroma_red_stride: chroma_width,
            }
        } else {
            let chroma_start = plane_luma_bytes;
            let chroma_stride = format.stride;
            let target_stride = chroma_width * 2;
            let mut chroma = vec![128u8; target_stride * chroma_height];
            let crop_chroma_top = format.crop_top / 2;
            let crop_chroma_left = (format.crop_left / 2) * 2;
            for y in 0..chroma_height {
                let source_offset = chroma_start + (crop_chroma_top + y) * chroma_stride + crop_chroma_left;
                let available = bytes.len().saturating_sub(source_offset).min(target_stride);
                if available > 0 {
                    chroma[y * target_stride..y * target_stride + available]
                        .copy_from_slice(&bytes[source_offset..source_offset + available]);
                }
            }
            DecodedPlanes::SemiPlanar420 {
                luma,
                luma_stride: width,
                chroma,
                chroma_stride: target_stride,
            }
        };

        Some(DecodedFrame {
            width,
            height,
            full_range: format.full_range,
            color_matrix: format.color_matrix,
            presentation_time_us: buffer_info.presentation_time_us,
            planes,
        })
    }
}

#[cfg(target_os = "android")]
impl Drop for MediaCodecDecoder {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.api.stop)(self.codec);
            let _ = (self.api.delete_codec)(self.codec);
        }
    }
}

/// Returns the start and length of the visible span along one side of an output picture.
///
/// `last` is inclusive. Without crop values the declared size trims the decoder's block padding.
#[cfg(target_os = "android")]
fn crop_span(first: Option<i32>, last: Option<i32>, coded: usize, declared: usize) -> (usize, usize) {
    let start = (first.unwrap_or(0).max(0) as usize).min(coded.saturating_sub(1));
    let length = match last {
        Some(last) => (last.max(0) as usize + 1).saturating_sub(start),
        None if declared > 0 => declared,
        None => coded,
    };
    (start, length.clamp(1, coded - start))
}

/// Reports whether Android system `AMediaCodec` can decode H.264 on this device.
pub fn h264_supported() -> bool {
    #[cfg(target_os = "android")]
    {
        *H264_AVAILABLE.get_or_init(|| probe_decoder(c"video/avc"))
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

/// Reports whether Android hardware `AMediaCodec` can decode HEVC on this device.
pub fn hevc_supported() -> bool {
    #[cfg(target_os = "android")]
    {
        *HEVC_AVAILABLE.get_or_init(|| probe_decoder(c"video/hevc"))
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(target_os = "android")]
fn probe_decoder(mime: &std::ffi::CStr) -> bool {
    let Some(api) = load_api() else {
        return false;
    };
    let codec = unsafe { (api.create_decoder_by_type)(mime.as_ptr()) };
    if codec.is_null() {
        return false;
    }
    unsafe {
        let _ = (api.delete_codec)(codec);
    }
    true
}

#[cfg(target_os = "android")]
unsafe fn attach_codec_specific_data(api: &MediaNdkApi, format: *mut c_void, config: &CodecConfig) {
    if config.parameter_sets.is_empty() {
        return;
    }
    match config.codec {
        VideoCodec::H264 => {
            let mut sps_bytes = Vec::new();
            let mut pps_bytes = Vec::new();
            for parameter_set in &config.parameter_sets {
                let nal_type = parameter_set.first().copied().unwrap_or(0) & 0x1F;
                if nal_type == H264_NAL_TYPE_SPS {
                    sps_bytes.extend_from_slice(&ANNEXB_START_CODE);
                    sps_bytes.extend_from_slice(parameter_set);
                } else if nal_type == H264_NAL_TYPE_PPS {
                    pps_bytes.extend_from_slice(&ANNEXB_START_CODE);
                    pps_bytes.extend_from_slice(parameter_set);
                } else {
                    sps_bytes.extend_from_slice(&ANNEXB_START_CODE);
                    sps_bytes.extend_from_slice(parameter_set);
                }
            }
            if !sps_bytes.is_empty() {
                (api.format_set_buffer)(format, c"csd-0".as_ptr(), sps_bytes.as_ptr().cast(), sps_bytes.len());
            }
            if !pps_bytes.is_empty() {
                (api.format_set_buffer)(format, c"csd-1".as_ptr(), pps_bytes.as_ptr().cast(), pps_bytes.len());
            }
        }
        VideoCodec::Hevc => {
            let mut combined = Vec::new();
            for parameter_set in &config.parameter_sets {
                combined.extend_from_slice(&ANNEXB_START_CODE);
                combined.extend_from_slice(parameter_set);
            }
            if !combined.is_empty() {
                (api.format_set_buffer)(format, c"csd-0".as_ptr(), combined.as_ptr().cast(), combined.len());
            }
        }
    }
}
