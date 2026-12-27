//! H.264 and HEVC encoding: Android's codec on a phone, `openh264` (H.264 only) in PC test builds.
//!
//! Used by `super::compression` and `crate::apple::media::video_assets` (movie writing). Uses
//! `super::{pictures, mediacodec_api}`.
//!
//! Main parts, in order: settings and frames, splitting a stream into NAL units, the encoder, and
//! its two backends.

use super::pictures::{self, Picture};

/// What a stream is to be like.
#[derive(Clone, Copy)]
pub(crate) struct Settings {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bit_rate: u32,
    pub(crate) frame_rate: f32,
    /// Frames from one key frame to the next.
    pub(crate) key_interval: u32,
    pub(crate) hevc: bool,
}

/// One encoded picture, its NAL units each behind a four-byte length.
pub(crate) struct EncodedFrame {
    pub(crate) data: Vec<u8>,
    pub(crate) keyframe: bool,
    pub(crate) time_us: i64,
}

/// The NAL units of a stream that separates them with start codes.
fn nal_units(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 <= stream.len() {
        if stream[at..at + 3] == [0, 0, 1] {
            starts.push(at + 3);
            at += 3;
        } else {
            at += 1;
        }
    }
    let mut units = Vec::new();
    for (place, &start) in starts.iter().enumerate() {
        let mut end = starts.get(place + 1).map_or(stream.len(), |next| next - 3);
        // A four-byte start code leaves a zero at the end of the unit before it.
        while end > start && stream[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            units.push(&stream[start..end]);
        }
    }
    units
}

/// Sorts a stream into parameter sets and the length-prefixed rest, and says if it is a key frame.
fn sort_units(stream: &[u8], hevc: bool, parameter_sets: &mut Vec<Vec<u8>>) -> (Vec<u8>, bool) {
    let mut data = Vec::new();
    let mut keyframe = false;
    let mut found = Vec::new();
    for unit in nal_units(stream) {
        let (is_parameter_set, is_key) = if hevc {
            let kind = (unit[0] >> 1) & 0x3F;
            ((32..=34).contains(&kind), (16..=21).contains(&kind))
        } else {
            let kind = unit[0] & 0x1F;
            (kind == 7 || kind == 8, kind == 5)
        };
        if is_parameter_set {
            found.push(unit.to_vec());
        } else {
            keyframe |= is_key;
            data.extend_from_slice(&(unit.len() as u32).to_be_bytes());
            data.extend_from_slice(unit);
        }
    }
    if !found.is_empty() {
        *parameter_sets = found;
    }
    (data, keyframe)
}

pub(crate) struct VideoEncoder {
    settings: Settings,
    parameter_sets: Vec<Vec<u8>>,
    frames_since_key: u32,
    backend: Backend,
}

impl VideoEncoder {
    /// An encoder for even sizes; odd ones are rounded up.
    pub(crate) fn new(mut settings: Settings) -> Result<VideoEncoder, String> {
        settings.width = settings.width.next_multiple_of(2).max(2);
        settings.height = settings.height.next_multiple_of(2).max(2);
        Ok(VideoEncoder {
            backend: Backend::new(&settings)?,
            settings,
            parameter_sets: Vec::new(),
            frames_since_key: 0,
        })
    }

    pub(crate) fn settings(&self) -> Settings {
        self.settings
    }

    /// The stream's parameter sets, known once the first frame has come out.
    pub(crate) fn parameter_sets(&self) -> &[Vec<u8>] {
        &self.parameter_sets
    }

    /// Feeds one picture; gives the frames that are ready, which may be none yet.
    pub(crate) fn encode(
        &mut self,
        picture: &Picture,
        time_us: i64,
        force_key: bool,
    ) -> Result<Vec<EncodedFrame>, String> {
        let (width, height) = (self.settings.width, self.settings.height);
        let key = force_key || self.frames_since_key >= self.settings.key_interval.max(1);
        self.frames_since_key = if key { 1 } else { self.frames_since_key + 1 };
        let streams = if (picture.width, picture.height) == (width, height) {
            self.backend.encode(picture, time_us, key)?
        } else {
            let fitted = pictures::resized(picture, width, height);
            self.backend.encode(&fitted, time_us, key)?
        };
        Ok(self.frames_from(streams))
    }

    /// Ends the stream and gives the frames still inside.
    pub(crate) fn finish(&mut self) -> Vec<EncodedFrame> {
        let streams = self.backend.finish();
        self.frames_from(streams)
    }

    fn frames_from(&mut self, streams: Vec<(Vec<u8>, i64)>) -> Vec<EncodedFrame> {
        let mut frames = Vec::new();
        for (stream, time_us) in streams {
            let (data, keyframe) = sort_units(&stream, self.settings.hevc, &mut self.parameter_sets);
            if !data.is_empty() {
                frames.push(EncodedFrame {
                    data,
                    keyframe,
                    time_us,
                });
            }
        }
        frames
    }
}

#[cfg(not(target_os = "android"))]
struct Backend {
    encoder: openh264::encoder::Encoder,
}

#[cfg(not(target_os = "android"))]
impl Backend {
    fn new(settings: &Settings) -> Result<Backend, String> {
        use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate};

        if settings.hevc {
            return Err("no HEVC encoder in a PC test build".into());
        }
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(settings.bit_rate))
            .max_frame_rate(FrameRate::from_hz(settings.frame_rate))
            .skip_frames(false);
        let encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config)
            .map_err(|error| format!("openh264 encoder: {error}"))?;
        Ok(Backend { encoder })
    }

    fn encode(&mut self, picture: &Picture, time_us: i64, key: bool) -> Result<Vec<(Vec<u8>, i64)>, String> {
        use openh264::formats::YUVSlices;

        let planes = pictures::planes(picture, crate::apple::media::core_video::FORMAT_YUV420_VIDEO_RANGE);
        let half = picture.width / 2;
        let source = YUVSlices::new(
            (&planes.luma, &planes.blue, &planes.red),
            (picture.width, picture.height),
            (picture.width, half, half),
        );
        if key {
            self.encoder.force_intra_frame();
        }
        let stream = self
            .encoder
            .encode(&source)
            .map_err(|error| format!("openh264 encode: {error}"))?;
        Ok(vec![(stream.to_vec(), time_us)])
    }

    /// `openh264` holds no frames back.
    fn finish(&mut self) -> Vec<(Vec<u8>, i64)> {
        Vec::new()
    }
}

#[cfg(target_os = "android")]
struct Backend {
    api: &'static super::mediacodec_api::MediaNdkApi,
    codec: *mut std::ffi::c_void,
}

// The codec is only reached through `&mut Backend`, so one thread uses it at a time.
#[cfg(target_os = "android")]
unsafe impl Send for Backend {}

#[cfg(target_os = "android")]
mod android {
    use std::ffi::CStr;

    pub(super) const CONFIGURE_ENCODE: u32 = 1;
    pub(super) const COLOR_FORMAT_NV12: i32 = 21;
    pub(super) const FLAG_END_OF_STREAM: u32 = 4;
    pub(super) const OUTPUT_FORMAT_CHANGED: isize = -2;
    pub(super) const TIMEOUT_US: i64 = 20_000;
    /// The most empty answers waited through for the last frames.
    pub(super) const DRAIN_TRIES: usize = 100;

    pub(super) fn mime(hevc: bool) -> &'static CStr {
        if hevc {
            c"video/hevc"
        } else {
            c"video/avc"
        }
    }
}

#[cfg(target_os = "android")]
impl Backend {
    fn new(settings: &Settings) -> Result<Backend, String> {
        use android::*;

        let api = super::mediacodec_api::load_api().ok_or("Android's codec library is missing")?;
        let codec = unsafe { (api.create_encoder_by_type)(mime(settings.hevc).as_ptr()) };
        if codec.is_null() {
            return Err("this phone has no such encoder".into());
        }
        let status = unsafe {
            let format = (api.format_new)();
            (api.format_set_string)(format, c"mime".as_ptr(), mime(settings.hevc).as_ptr());
            let seconds = (settings.key_interval as f32 / settings.frame_rate.max(1.0))
                .round()
                .max(1.0);
            for (name, value) in [
                (c"width", settings.width as i32),
                (c"height", settings.height as i32),
                (c"color-format", COLOR_FORMAT_NV12),
                (c"bitrate", settings.bit_rate as i32),
                (c"frame-rate", settings.frame_rate.round().max(1.0) as i32),
                (c"i-frame-interval", seconds as i32),
            ] {
                (api.format_set_int32)(format, name.as_ptr(), value);
            }
            let null = std::ptr::null_mut();
            let configured = (api.configure)(codec, format, null, null, CONFIGURE_ENCODE);
            (api.format_delete)(format);
            if configured == 0 {
                (api.start)(codec)
            } else {
                configured
            }
        };
        if status != 0 {
            unsafe { (api.delete_codec)(codec) };
            return Err(format!("the encoder refused these settings ({status})"));
        }
        Ok(Backend { api, codec })
    }

    fn encode(&mut self, picture: &Picture, time_us: i64, key: bool) -> Result<Vec<(Vec<u8>, i64)>, String> {
        use android::*;

        if key {
            unsafe {
                if let Some(set) = self.api.set_parameters {
                    let parameters = (self.api.format_new)();
                    (self.api.format_set_int32)(parameters, c"request-sync".as_ptr(), 0);
                    set(self.codec, parameters);
                    (self.api.format_delete)(parameters);
                }
            }
        }
        let planes = pictures::planes(picture, crate::apple::media::core_video::FORMAT_YUV420_VIDEO_RANGE);
        let mut pixels = planes.luma;
        for (&blue, &red) in planes.blue.iter().zip(&planes.red) {
            pixels.extend_from_slice(&[blue, red]);
        }
        let mut done = Vec::new();
        let slot = unsafe { (self.api.dequeue_input_buffer)(self.codec, TIMEOUT_US) };
        if slot < 0 {
            return Err("the encoder takes no more input".into());
        }
        unsafe {
            let mut room = 0;
            let input = (self.api.get_input_buffer)(self.codec, slot as usize, &mut room);
            if input.is_null() || room < pixels.len() {
                return Err("the encoder's input is too small".into());
            }
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), input, pixels.len());
            (self.api.queue_input_buffer)(self.codec, slot as usize, 0, pixels.len(), time_us as u64, 0);
        }
        self.collect(&mut done, false);
        Ok(done)
    }

    fn finish(&mut self) -> Vec<(Vec<u8>, i64)> {
        use android::*;

        let mut done = Vec::new();
        let slot = unsafe { (self.api.dequeue_input_buffer)(self.codec, TIMEOUT_US) };
        if slot >= 0 {
            unsafe { (self.api.queue_input_buffer)(self.codec, slot as usize, 0, 0, 0, FLAG_END_OF_STREAM) };
            self.collect(&mut done, true);
        }
        done
    }

    /// Takes what the codec has ready; with `to_the_end` waits for the end of the stream.
    fn collect(&mut self, done: &mut Vec<(Vec<u8>, i64)>, to_the_end: bool) {
        use android::*;

        let mut empty = 0;
        loop {
            let mut facts = super::mediacodec_api::MediaCodecBufferInfo::default();
            let wait = if to_the_end { TIMEOUT_US } else { 0 };
            let slot = unsafe { (self.api.dequeue_output_buffer)(self.codec, &mut facts, wait) };
            if slot == OUTPUT_FORMAT_CHANGED {
                continue;
            }
            if slot < 0 {
                empty += 1;
                if !to_the_end || empty > DRAIN_TRIES {
                    return;
                }
                continue;
            }
            unsafe {
                let mut room = 0;
                let output = (self.api.get_output_buffer)(self.codec, slot as usize, &mut room);
                if !output.is_null() && facts.size > 0 {
                    let start = output.add(facts.offset.max(0) as usize);
                    let bytes = std::slice::from_raw_parts(start, facts.size as usize);
                    done.push((bytes.to_vec(), facts.presentation_time_us));
                }
                (self.api.release_output_buffer)(self.codec, slot as usize, false);
            }
            if facts.flags & FLAG_END_OF_STREAM != 0 {
                return;
            }
        }
    }
}

#[cfg(target_os = "android")]
impl Drop for Backend {
    fn drop(&mut self) {
        unsafe {
            (self.api.stop)(self.codec);
            (self.api.delete_codec)(self.codec);
        }
    }
}
