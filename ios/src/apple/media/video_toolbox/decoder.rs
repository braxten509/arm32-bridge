//! Unified H.264 and HEVC video decoder over `AMediaCodec` and `openh264`.
//!
//! Used by `super::{format_description, mp4_video, session, video_stream}` and
//! `crate::apple::media::media::video_output`. Uses `super::{bitstream, mediacodec, yuv}` and the
//! `openh264` crate for software H.264 decoding on Linux and as an Android fallback.
//!
//! Main parts, in order: codec constants, `VideoCodec` and `CodecConfig`, `VideoDecoder`, the
//! software backend, and private helpers.

use super::bitstream::{holds_h264_picture, packet_to_annexb, parameter_sets_to_annexb};
use super::mediacodec;
use super::yuv::{DecodedFrame, DecodedPlanes};
use openh264::decoder::{DecodedYUV, Decoder as OpenH264Decoder, DecoderConfig, Flush};
use openh264::formats::YUVSource;
use openh264::OpenH264API;

pub const CODEC_H264: u32 = u32::from_be_bytes(*b"avc1");
pub const CODEC_H264_AVC3: u32 = u32::from_be_bytes(*b"avc3");
pub const CODEC_HEVC: u32 = u32::from_be_bytes(*b"hvc1");
pub const CODEC_HEVC_HEV1: u32 = u32::from_be_bytes(*b"hev1");

/// More pictures than H.264 ever holds back for reordering; beyond it a time is stale.
const MAX_WAITING_TIMES: usize = 32;

/// Supported compressed video codecs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoCodec {
    H264,
    Hevc,
}

/// Decoder initialization parameters derived from a format description or MP4 `stsd` entry.
#[derive(Clone, Debug)]
pub struct CodecConfig {
    pub codec: VideoCodec,
    pub width: u32,
    pub height: u32,
    /// Byte width of AVCC/HVCC NAL length prefixes (`1`, `2`, or `4`), or `0` for Annex-B input.
    pub nal_length_size: usize,
    /// Raw parameter-set NAL units without start codes (SPS/PPS or VPS/SPS/PPS).
    pub parameter_sets: Vec<Vec<u8>>,
}

/// Active H.264 or HEVC decoder backed by Android `AMediaCodec` or Cisco `openh264`.
pub struct VideoDecoder {
    config: CodecConfig,
    backend: DecoderBackend,
}

enum DecoderBackend {
    #[cfg(target_os = "android")]
    Android(mediacodec::MediaCodecDecoder),
    OpenH264(OpenH264Backend),
}

struct OpenH264Backend {
    decoder: OpenH264Decoder,
    parameter_sets_annexb: Vec<u8>,
    parameter_sets_sent: bool,
    /// Times of pictures fed in and not yet shown, in microseconds.
    waiting_times: Vec<i64>,
}

impl VideoDecoder {
    /// Creates a video decoder for `config`, preferring hardware `AMediaCodec` on Android.
    pub fn new(config: CodecConfig) -> Result<Self, String> {
        #[cfg(target_os = "android")]
        {
            match mediacodec::MediaCodecDecoder::new(&config) {
                Ok(hardware) => {
                    return Ok(Self {
                        config,
                        backend: DecoderBackend::Android(hardware),
                    });
                }
                Err(error) => {
                    crate::log!("VideoToolbox: AMediaCodec unavailable ({error}); trying software fallback");
                }
            }
        }
        match config.codec {
            VideoCodec::H264 => {
                let software = OpenH264Backend::new(&config)?;
                Ok(Self {
                    config,
                    backend: DecoderBackend::OpenH264(software),
                })
            }
            VideoCodec::Hevc => Err("HEVC decoding requires Android hardware AMediaCodec".to_string()),
        }
    }

    /// Decodes one compressed packet (AVCC/HVCC or Annex-B) into zero or more YUV 4:2:0 frames.
    pub fn decode_packet(&mut self, packet: &[u8], presentation_time_us: i64) -> Result<Vec<DecodedFrame>, String> {
        if packet.is_empty() {
            return Ok(Vec::new());
        }
        let annexb = packet_to_annexb(packet, self.config.nal_length_size);
        if annexb.is_empty() {
            return Ok(Vec::new());
        }
        match &mut self.backend {
            #[cfg(target_os = "android")]
            DecoderBackend::Android(hardware) => hardware.decode_annexb(&annexb, presentation_time_us),
            DecoderBackend::OpenH264(software) => software.decode_annexb(&annexb, presentation_time_us),
        }
    }

    /// Hands out pictures the decoder is holding back, keeping it able to decode what follows.
    pub fn drain_delayed(&mut self) -> Result<Vec<DecodedFrame>, String> {
        match &mut self.backend {
            #[cfg(target_os = "android")]
            DecoderBackend::Android(hardware) => hardware.drain_delayed(),
            DecoderBackend::OpenH264(software) => software.flush(),
        }
    }

    /// Ends the stream and returns every picture still buffered inside the decoder.
    pub fn flush(&mut self) -> Result<Vec<DecodedFrame>, String> {
        match &mut self.backend {
            #[cfg(target_os = "android")]
            DecoderBackend::Android(hardware) => hardware.flush_frames(),
            DecoderBackend::OpenH264(software) => software.flush(),
        }
    }

    /// Resets decoder state so playback can seek cleanly to another keyframe.
    pub fn reset(&mut self) -> Result<(), String> {
        match &mut self.backend {
            #[cfg(target_os = "android")]
            DecoderBackend::Android(hardware) => hardware.reset(),
            DecoderBackend::OpenH264(software) => software.reset(&self.config),
        }
    }

    /// Reports whether this decoder instance is backed by Android hardware `AMediaCodec`.
    pub fn using_hardware(&self) -> bool {
        match self.backend {
            #[cfg(target_os = "android")]
            DecoderBackend::Android(_) => true,
            DecoderBackend::OpenH264(_) => false,
        }
    }

    /// Reports whether `codec_fourcc` can be decoded on this platform (in hardware or software).
    pub fn is_hardware_supported(codec_fourcc: u32) -> bool {
        match codec_from_fourcc(codec_fourcc) {
            Some(VideoCodec::H264) => true,
            Some(VideoCodec::Hevc) => mediacodec::hevc_supported(),
            None => false,
        }
    }
}

impl OpenH264Backend {
    fn new(config: &CodecConfig) -> Result<Self, String> {
        let decoder = make_openh264_decoder()?;
        let parameter_sets_annexb = parameter_sets_to_annexb(&config.parameter_sets);
        let mut backend = Self {
            decoder,
            parameter_sets_annexb,
            parameter_sets_sent: false,
            waiting_times: Vec::new(),
        };
        backend.send_parameter_sets_if_needed()?;
        Ok(backend)
    }

    fn send_parameter_sets_if_needed(&mut self) -> Result<(), String> {
        if self.parameter_sets_sent || self.parameter_sets_annexb.is_empty() {
            return Ok(());
        }
        let _ = self.decoder.decode(&self.parameter_sets_annexb);
        self.parameter_sets_sent = true;
        Ok(())
    }

    fn decode_annexb(&mut self, annexb: &[u8], presentation_time_us: i64) -> Result<Vec<DecodedFrame>, String> {
        self.send_parameter_sets_if_needed()?;
        let holds_picture = holds_h264_picture(annexb);
        if holds_picture {
            if self.waiting_times.len() >= MAX_WAITING_TIMES {
                take_earliest(&mut self.waiting_times);
            }
            self.waiting_times.push(presentation_time_us);
        }
        let decoded = match self.decoder.decode(annexb) {
            Ok(decoded) => decoded,
            Err(error) => {
                if holds_picture {
                    self.waiting_times.pop();
                }
                return Err(format!("openh264 decode failed: {error}"));
            }
        };
        // Pictures come out in display order, so each takes the earliest time still waiting.
        Ok(decoded
            .map(|yuv| {
                let time = take_earliest(&mut self.waiting_times).unwrap_or(presentation_time_us);
                copy_openh264_yuv(&yuv, time)
            })
            .into_iter()
            .collect())
    }

    fn flush(&mut self) -> Result<Vec<DecodedFrame>, String> {
        let remaining = self
            .decoder
            .flush_remaining()
            .map_err(|error| format!("openh264 flush failed: {error}"))?;
        let waiting_times = &mut self.waiting_times;
        Ok(remaining
            .iter()
            .map(|yuv| copy_openh264_yuv(yuv, take_earliest(waiting_times).unwrap_or(0)))
            .collect())
    }

    fn reset(&mut self, config: &CodecConfig) -> Result<(), String> {
        self.decoder = make_openh264_decoder()?;
        self.parameter_sets_annexb = parameter_sets_to_annexb(&config.parameter_sets);
        self.parameter_sets_sent = false;
        self.waiting_times.clear();
        self.send_parameter_sets_if_needed()
    }
}

/// Maps an Apple/ISO BMFF FourCC (`avc1`, `avc3`, `hvc1`, `hev1`) to `VideoCodec`.
pub fn codec_from_fourcc(codec_fourcc: u32) -> Option<VideoCodec> {
    match codec_fourcc {
        CODEC_H264 | CODEC_H264_AVC3 => Some(VideoCodec::H264),
        CODEC_HEVC | CODEC_HEVC_HEV1 => Some(VideoCodec::Hevc),
        _ => None,
    }
}

fn take_earliest(times: &mut Vec<i64>) -> Option<i64> {
    let (position, _) = times.iter().enumerate().min_by_key(|(_, &time)| time)?;
    Some(times.remove(position))
}

fn make_openh264_decoder() -> Result<OpenH264Decoder, String> {
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    OpenH264Decoder::with_api_config(OpenH264API::from_source(), config)
        .map_err(|error| format!("failed to initialize openh264 decoder: {error}"))
}

fn copy_openh264_yuv(yuv: &DecodedYUV<'_>, presentation_time_us: i64) -> DecodedFrame {
    let (width, height) = yuv.dimensions();
    let (luma_stride, chroma_blue_stride, chroma_red_stride) = yuv.strides();
    DecodedFrame {
        width,
        height,
        full_range: false,
        color_matrix: DecodedFrame::default_matrix(width, height),
        presentation_time_us,
        planes: DecodedPlanes::Planar420 {
            luma: yuv.y().to_vec(),
            luma_stride,
            chroma_blue: yuv.u().to_vec(),
            chroma_blue_stride,
            chroma_red: yuv.v().to_vec(),
            chroma_red_stride,
        },
    }
}
