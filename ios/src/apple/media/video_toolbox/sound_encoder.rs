//! AAC encoding with Android's own codec; a PC test build has none.
//!
//! Used by `crate::apple::media::video_assets` (movie writing). Uses `super::mediacodec_api`.
//!
//! Main parts, in order: `SoundSettings` with the decoder's setup bytes, `SoundEncoder`, and its
//! Android backend.

/// The frames of one AAC packet.
pub(crate) const PACKET_FRAMES: usize = 1024;

/// The rates AAC has numbers for, in that order.
const RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350,
];
/// The "low complexity" kind of AAC, the usual one.
const LOW_COMPLEXITY: u8 = 2;

#[derive(Clone, Copy)]
pub(crate) struct SoundSettings {
    pub(crate) rate: u32,
    pub(crate) channels: u16,
    pub(crate) bit_rate: u32,
}

/// What a decoder has to know first (`AudioSpecificConfig`); `None` for a sound AAC can't hold.
pub(crate) fn decoder_setup(rate: u32, channels: u16) -> Option<Vec<u8>> {
    let place = RATES.iter().position(|&known| known == rate)? as u8;
    // Eight channels have the number 7; seven have none.
    let layout = match channels {
        1..=6 => channels as u8,
        8 => 7,
        _ => return None,
    };
    Some(vec![LOW_COMPLEXITY << 3 | place >> 1, place << 7 | layout << 3])
}

pub(crate) struct SoundEncoder {
    #[cfg(target_os = "android")]
    backend: android::Backend,
}

#[cfg(not(target_os = "android"))]
impl SoundEncoder {
    pub(crate) fn new(settings: SoundSettings) -> Result<SoundEncoder, String> {
        Err(format!(
            "no AAC encoder in a PC test build ({} Hz, {} channels, {} bits a second)",
            settings.rate, settings.channels, settings.bit_rate
        ))
    }

    pub(crate) fn encode(&mut self, _pcm: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        Ok(Vec::new())
    }

    pub(crate) fn finish(&mut self) -> Result<Vec<Vec<u8>>, String> {
        Ok(Vec::new())
    }
}

#[cfg(target_os = "android")]
impl SoundEncoder {
    pub(crate) fn new(settings: SoundSettings) -> Result<SoundEncoder, String> {
        Ok(SoundEncoder {
            backend: android::Backend::new(settings)?,
        })
    }

    /// Feeds interleaved 16-bit samples; gives the packets that are ready, which may be none yet.
    pub(crate) fn encode(&mut self, pcm: &[u8]) -> Result<Vec<Vec<u8>>, String> {
        self.backend.encode(pcm)
    }

    /// Ends the sound and gives the packets still inside.
    pub(crate) fn finish(&mut self) -> Result<Vec<Vec<u8>>, String> {
        self.backend.finish()
    }
}

#[cfg(target_os = "android")]
mod android {
    use std::ffi::c_void;

    use super::super::mediacodec_api::{load_api, MediaCodecBufferInfo, MediaNdkApi};
    use super::{SoundSettings, LOW_COMPLEXITY};

    const CONFIGURE_ENCODE: u32 = 1;
    const FLAG_SETUP: u32 = 2;
    const FLAG_END_OF_STREAM: u32 = 4;
    const TRY_AGAIN: isize = -1;
    const TIMEOUT_US: i64 = 10_000;
    /// The most empty answers in a row before the codec counts as stuck.
    const MOST_TRIES: usize = 200;

    pub(super) struct Backend {
        api: &'static MediaNdkApi,
        codec: *mut c_void,
        settings: SoundSettings,
        fed_frames: u64,
    }

    // The codec is only reached through `&mut Backend`, so one thread uses it at a time.
    unsafe impl Send for Backend {}

    impl Backend {
        pub(super) fn new(settings: SoundSettings) -> Result<Backend, String> {
            let api = load_api().ok_or("Android's codec library is missing")?;
            let mime = c"audio/mp4a-latm";
            let codec = unsafe { (api.create_encoder_by_type)(mime.as_ptr()) };
            if codec.is_null() {
                return Err("this phone has no AAC encoder".into());
            }
            let status = unsafe {
                let format = (api.format_new)();
                (api.format_set_string)(format, c"mime".as_ptr(), mime.as_ptr());
                for (name, value) in [
                    (c"sample-rate", settings.rate as i32),
                    (c"channel-count", i32::from(settings.channels)),
                    (c"bitrate", settings.bit_rate as i32),
                    (c"aac-profile", i32::from(LOW_COMPLEXITY)),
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
                return Err(format!("the AAC encoder refused these settings ({status})"));
            }
            Ok(Backend {
                api,
                codec,
                settings,
                fed_frames: 0,
            })
        }

        pub(super) fn encode(&mut self, pcm: &[u8]) -> Result<Vec<Vec<u8>>, String> {
            let mut done = Vec::new();
            let mut rest = pcm;
            while !rest.is_empty() {
                let taken = self.feed(rest, 0, &mut done)?;
                rest = &rest[taken..];
                self.collect(&mut done, 0);
            }
            Ok(done)
        }

        pub(super) fn finish(&mut self) -> Result<Vec<Vec<u8>>, String> {
            let mut done = Vec::new();
            self.feed(&[], FLAG_END_OF_STREAM, &mut done)?;
            for _ in 0..MOST_TRIES {
                if self.collect(&mut done, TIMEOUT_US) {
                    return Ok(done);
                }
            }
            Err("the AAC encoder did not end".into())
        }

        /// Gives the codec as much of `pcm` as one of its buffers holds, and says how much that was.
        fn feed(&mut self, pcm: &[u8], flags: u32, done: &mut Vec<Vec<u8>>) -> Result<usize, String> {
            let frame = usize::from(self.settings.channels) * 2;
            for _ in 0..MOST_TRIES {
                let slot = unsafe { (self.api.dequeue_input_buffer)(self.codec, TIMEOUT_US) };
                if slot < 0 {
                    // It may be waiting for its packets to be taken.
                    self.collect(done, 0);
                    continue;
                }
                let time_us = self.fed_frames * 1_000_000 / u64::from(self.settings.rate);
                let status;
                let taken;
                unsafe {
                    let mut room = 0;
                    let input = (self.api.get_input_buffer)(self.codec, slot as usize, &mut room);
                    taken = pcm.len().min(room / frame * frame);
                    if input.is_null() || (taken == 0 && !pcm.is_empty()) {
                        return Err("the AAC encoder's input is too small".into());
                    }
                    std::ptr::copy_nonoverlapping(pcm.as_ptr(), input, taken);
                    status = (self.api.queue_input_buffer)(self.codec, slot as usize, 0, taken, time_us, flags);
                }
                if status != 0 {
                    return Err(format!("the AAC encoder refused the sound ({status})"));
                }
                self.fed_frames += (taken / frame) as u64;
                return Ok(taken);
            }
            Err("the AAC encoder takes no more input".into())
        }

        /// Takes the packets that are ready; `true` once the stream has ended.
        fn collect(&mut self, done: &mut Vec<Vec<u8>>, wait_us: i64) -> bool {
            loop {
                let mut facts = MediaCodecBufferInfo::default();
                let slot = unsafe { (self.api.dequeue_output_buffer)(self.codec, &mut facts, wait_us) };
                if slot == TRY_AGAIN {
                    return false;
                }
                if slot < 0 {
                    // The format or the buffers changed, which says nothing new here.
                    if slot < -3 {
                        return false;
                    }
                    continue;
                }
                unsafe {
                    let mut room = 0;
                    let output = (self.api.get_output_buffer)(self.codec, slot as usize, &mut room);
                    // The setup bytes are made by `decoder_setup`.
                    if !output.is_null() && facts.size > 0 && facts.flags & FLAG_SETUP == 0 {
                        let start = output.add(facts.offset.max(0) as usize);
                        done.push(std::slice::from_raw_parts(start, facts.size as usize).to_vec());
                    }
                    (self.api.release_output_buffer)(self.codec, slot as usize, false);
                }
                if facts.flags & FLAG_END_OF_STREAM != 0 {
                    return true;
                }
            }
        }
    }

    impl Drop for Backend {
        fn drop(&mut self) {
            unsafe {
                (self.api.stop)(self.codec);
                (self.api.delete_codec)(self.codec);
            }
        }
    }
}
