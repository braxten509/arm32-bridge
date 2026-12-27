//! PCM sample conversion, channel remapping, and compressed packet decoding for audio queues.
//!
//! Used by `audio_queue`, `sound::music_decode`, and `media::video_assets` to decode linear PCM,
//! IMA4, DVI IMA ADPCM, u-law, A-law, MP3, AAC/HE-AAC, and ALAC packets into floats. Uses
//! `audio_file`, `sound::four_cc`, and `symphonia`.
//!
//! Main parts, in order: codec four-CC and IMA step tables, `Decoder` type and methods, public
//! PCM/remapping/IMA4/cookie helpers, and private ADPCM/companded/ALAC decoders.

use super::super::audio_file::{self, four, Asbd, FLAG_BIG_ENDIAN, FLAG_FLOAT, FLAG_SIGNED, LPCM};
use super::super::sound;

const IMA4: u32 = four(b"ima4");
const DVI_IMA: u32 = 0x6D73_0011;
const MP3: u32 = four(b".mp3");
const AAC: u32 = four(b"aac ");
const HE_AAC: u32 = four(b"aach");
const HE_AAC_2: u32 = four(b"aacp");
const ALAC: u32 = four(b"alac");
const ULAW: u32 = four(b"ulaw");
const ALAW: u32 = four(b"alaw");

const IMA4_CHANNEL_BYTES: usize = 34;
const IMA4_BLOCK_SAMPLES: usize = 64;
const MAX_STEP_INDEX: i32 = 88;
const ALAC_CONFIG_SIZE: usize = 24;

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];
const INDEX_STEPS: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

enum Kind {
    Pcm,
    Ima4,
    Dvi,
    Ulaw,
    Alaw,
    Other(Box<dyn symphonia::core::codecs::Decoder>),
}

/// Turns packets of one format into interleaved floats with the format's channel count.
pub struct Decoder {
    kind: Kind,
    format: Asbd,
    /// The rate decoded sound comes out at (HE-AAC decodes at its core rate).
    pub rate: f64,
}

impl Decoder {
    pub fn supported(format: &Asbd) -> bool {
        match format.format {
            LPCM => pcm_supported(format),
            IMA4 | DVI_IMA | ULAW | ALAW | MP3 | AAC | HE_AAC | HE_AAC_2 | ALAC => format.channels > 0,
            _ => false,
        }
    }

    pub fn new(format: &Asbd, cookie: &[u8]) -> Result<Decoder, String> {
        use symphonia::core::audio::Channels;
        use symphonia::core::codecs::{
            CodecParameters, DecoderOptions, CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_MP3,
        };

        let kind = match format.format {
            LPCM if pcm_supported(format) => Kind::Pcm,
            IMA4 => Kind::Ima4,
            DVI_IMA => Kind::Dvi,
            ULAW => Kind::Ulaw,
            ALAW => Kind::Alaw,
            MP3 | AAC | HE_AAC | HE_AAC_2 | ALAC => {
                let mut params = CodecParameters::new();
                params
                    .with_sample_rate(format.rate.max(1.0) as u32)
                    .with_channels(Channels::from_bits_truncate((1u32 << format.channels.clamp(1, 8)) - 1));
                match format.format {
                    MP3 => {
                        params.for_codec(CODEC_TYPE_MP3);
                    }
                    ALAC => {
                        params
                            .for_codec(CODEC_TYPE_ALAC)
                            .with_extra_data(alac_config(cookie).into_boxed_slice());
                    }
                    _ => {
                        let config = config_from_cookie(cookie).unwrap_or_else(|| {
                            let core = if format.format == AAC {
                                format.rate
                            } else {
                                format.rate / 2.0
                            };
                            audio_file::audio_specific_config(2, core as u32, format.channels)
                        });
                        params
                            .for_codec(CODEC_TYPE_AAC)
                            .with_extra_data(config.into_boxed_slice());
                    }
                }
                let made = std::panic::catch_unwind(|| {
                    symphonia::default::get_codecs().make(&params, &DecoderOptions::default())
                });
                Kind::Other(
                    made.map_err(|_| "the decoder refused the stream".to_string())?
                        .map_err(|error| error.to_string())?,
                )
            }
            _ => return Err(format!("format {} isn't supported", sound::four_cc(format.format))),
        };
        Ok(Decoder {
            kind,
            format: *format,
            rate: format.rate,
        })
    }

    /// Whether several fixed-size packets may be decoded as one contiguous slice.
    pub fn joins_packets(&self) -> bool {
        !matches!(self.kind, Kind::Other(_))
    }

    /// Appends one packet's sound, filling `frames` of silence if a codec rejects the packet.
    ///
    /// Answers false when the packet was rejected.
    pub fn decode(&mut self, packet: &[u8], frames: u32, out: &mut Vec<f32>) -> bool {
        let channels = self.format.channels.max(1) as usize;
        match &mut self.kind {
            Kind::Pcm => read_pcm(packet, &self.format, out),
            Kind::Ima4 => {
                for chunk in packet.chunks_exact(IMA4_CHANNEL_BYTES * channels) {
                    decode_ima4(chunk, channels, out);
                }
            }
            Kind::Dvi => {
                let block = (self.format.bytes_per_packet as usize).max(4 * channels);
                for chunk in packet.chunks(block) {
                    decode_dvi(chunk, channels, out);
                }
            }
            Kind::Ulaw => out.extend(packet.iter().map(|&code| ulaw(code))),
            Kind::Alaw => out.extend(packet.iter().map(|&code| alaw(code))),
            Kind::Other(decoder) => {
                use symphonia::core::audio::SampleBuffer;
                let packet = symphonia::core::formats::Packet::new_from_slice(0, 0, frames as u64, packet);
                // A broken packet can make the decoder panic: that is silence too.
                let decoded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let decoded = decoder.decode(&packet).ok()?;
                    let spec = *decoded.spec();
                    let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    samples.copy_interleaved_ref(decoded);
                    Some((spec, samples))
                }));
                match decoded {
                    Ok(Some((spec, samples))) => {
                        self.rate = spec.rate as f64;
                        remap(samples.samples(), spec.channels.count(), channels, out);
                    }
                    _ => {
                        // Silence at the rate the decoder works in.
                        let count = (frames as f64 * self.rate / self.format.rate.max(1.0)) as usize;
                        out.resize(out.len() + count * channels, 0.0);
                        return false;
                    }
                }
            }
        }
        true
    }
}

/// Linear PCM this layer reads and writes: whole-byte samples, interleaved.
pub fn pcm_supported(format: &Asbd) -> bool {
    format.format == LPCM
        && format.channels > 0
        && format.flags & audio_file::FLAG_NON_INTERLEAVED == 0
        && matches!(
            (format.flags & FLAG_FLOAT != 0, format.bits),
            (true, 32 | 64) | (false, 8 | 16 | 24 | 32)
        )
}

/// Appends PCM bytes as floats in `-1.0..=1.0`, interleaved.
pub fn read_pcm(bytes: &[u8], format: &Asbd, out: &mut Vec<f32>) {
    let sample = format.bits.div_ceil(8) as usize;
    let channels = format.channels as usize;
    let (float, big, signed) = (
        format.flags & FLAG_FLOAT != 0,
        format.flags & FLAG_BIG_ENDIAN != 0,
        format.flags & FLAG_SIGNED != 0,
    );
    let fraction = (format.flags >> 7) & 0x3F;
    for frame in bytes.chunks_exact(stride(format)) {
        for channel in 0..channels {
            let mut raw = [0u8; 8];
            raw[..sample].copy_from_slice(&frame[channel * sample..(channel + 1) * sample]);
            if big {
                raw[..sample].reverse();
            }
            out.push(match (float, sample) {
                (true, 4) => f32::from_le_bytes(raw[..4].try_into().unwrap()),
                (true, 8) => f64::from_le_bytes(raw) as f32,
                (false, 1) if signed => raw[0] as i8 as f32 / 128.0,
                (false, 1) => (raw[0] as f32 - 128.0) / 128.0,
                (false, 2) => i16::from_le_bytes([raw[0], raw[1]]) as f32 / 32768.0,
                (false, 3) => (i32::from_le_bytes([0, raw[0], raw[1], raw[2]]) >> 8) as f32 / 8388608.0,
                (false, 4) if fraction > 0 => {
                    i32::from_le_bytes(raw[..4].try_into().unwrap()) as f32 / (1u64 << fraction) as f32
                }
                (false, 4) => i32::from_le_bytes(raw[..4].try_into().unwrap()) as f32 / 2147483648.0,
                _ => 0.0,
            });
        }
    }
}

/// Writes interleaved floats as PCM bytes in `format`.
pub fn write_pcm(samples: &[f32], format: &Asbd, out: &mut [u8]) {
    let sample = format.bits.div_ceil(8) as usize;
    let channels = format.channels as usize;
    let (float, big, signed) = (
        format.flags & FLAG_FLOAT != 0,
        format.flags & FLAG_BIG_ENDIAN != 0,
        format.flags & FLAG_SIGNED != 0,
    );
    let fraction = (format.flags >> 7) & 0x3F;
    let frame_stride = stride(format);
    for (frame, values) in out.chunks_exact_mut(frame_stride).zip(samples.chunks_exact(channels)) {
        for (channel, &value) in values.iter().enumerate() {
            let clamped = if float { value } else { value.clamp(-1.0, 1.0) };
            let mut raw = [0u8; 8];
            match (float, sample) {
                (true, 4) => raw[..4].copy_from_slice(&clamped.to_le_bytes()),
                (true, 8) => raw.copy_from_slice(&(clamped as f64).to_le_bytes()),
                (false, 1) if signed => raw[0] = (clamped * 127.0).round() as i8 as u8,
                (false, 1) => raw[0] = (clamped * 127.0 + 128.0).round() as u8,
                (false, 2) => raw[..2].copy_from_slice(&((clamped * 32767.0).round() as i16).to_le_bytes()),
                (false, 3) => raw[..3].copy_from_slice(&((clamped * 8388607.0).round() as i32).to_le_bytes()[..3]),
                (false, 4) if fraction > 0 => {
                    raw[..4].copy_from_slice(&((clamped as f64 * (1u64 << fraction) as f64) as i32).to_le_bytes())
                }
                (false, 4) => raw[..4].copy_from_slice(&((clamped as f64 * 2147483647.0) as i32).to_le_bytes()),
                _ => {}
            }
            if big {
                raw[..sample].reverse();
            }
            frame[channel * sample..(channel + 1) * sample].copy_from_slice(&raw[..sample]);
        }
    }
}

/// Changes the number of channels of interleaved samples.
pub fn remap(samples: &[f32], from: usize, to: usize, out: &mut Vec<f32>) {
    if from == to || from == 0 {
        out.extend_from_slice(samples);
        return;
    }
    for frame in samples.chunks_exact(from) {
        for channel in 0..to {
            out.push(match (from, to) {
                (1, _) => frame[0],
                (_, 1) => (frame[0] + frame[1]) * 0.5,
                _ if channel < from => frame[channel],
                _ => 0.0,
            });
        }
    }
}

/// Apple IMA4: 34 bytes per channel (2-byte header plus 64 nibbles).
pub fn decode_ima4(packet: &[u8], channels: usize, out: &mut Vec<f32>) {
    let start = out.len();
    out.resize(start + IMA4_BLOCK_SAMPLES * channels, 0.0);
    for (channel, block) in packet.chunks_exact(IMA4_CHANNEL_BYTES).take(channels).enumerate() {
        let header = u16::from_be_bytes([block[0], block[1]]);
        let mut predictor = (header & 0xFF80) as i16 as i32;
        let mut index = ((header & 0x7F) as i32).min(MAX_STEP_INDEX);
        for (i, byte) in block[2..].iter().enumerate() {
            for (half, nibble) in [byte & 0xF, byte >> 4].into_iter().enumerate() {
                let sample = ima_nibble(nibble, &mut predictor, &mut index);
                out[start + (i * 2 + half) * channels + channel] = sample as f32 / 32768.0;
            }
        }
    }
}

/// Extracts `AudioSpecificConfig` from an AAC magic cookie (ES descriptor or raw config).
pub fn config_from_cookie(cookie: &[u8]) -> Option<Vec<u8>> {
    fn descriptor(bytes: &[u8], at: usize) -> Option<(u8, usize, usize)> {
        let tag = *bytes.get(at)?;
        let mut length = 0usize;
        let mut i = at + 1;
        for _ in 0..4 {
            let byte = *bytes.get(i)?;
            i += 1;
            length = (length << 7) | (byte & 0x7F) as usize;
            if byte & 0x80 == 0 {
                break;
            }
        }
        Some((tag, i, length))
    }

    let start = match cookie.windows(4).position(|window| window == b"esds") {
        Some(at) => at + 8,
        None if cookie.first() == Some(&0x03) => 0,
        None => return (cookie.len() >= 2).then(|| cookie.to_vec()),
    };
    let (tag, mut at, _) = descriptor(cookie, start)?;
    if tag != 0x03 {
        return None;
    }
    let flags = *cookie.get(at + 2)?;
    at += 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + *cookie.get(at)? as usize;
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let (tag, body, _) = descriptor(cookie, at)?;
    if tag != 0x04 {
        return None;
    }
    let (tag, body, length) = descriptor(cookie, body + 13)?;
    (tag == 0x05).then(|| cookie.get(body..body + length).map(|slice| slice.to_vec()))?
}

pub(super) fn stride(format: &Asbd) -> usize {
    (format.bytes_per_frame as usize).max(format.bits.div_ceil(8) as usize * format.channels as usize)
}

/// One IMA ADPCM nibble: updates the predictor and step index, returning the decoded sample.
fn ima_nibble(nibble: u8, predictor: &mut i32, index: &mut i32) -> i16 {
    let step = STEPS[*index as usize];
    let mut diff = step >> 3;
    if nibble & 1 != 0 {
        diff += step >> 2;
    }
    if nibble & 2 != 0 {
        diff += step >> 1;
    }
    if nibble & 4 != 0 {
        diff += step;
    }
    if nibble & 8 != 0 {
        diff = -diff;
    }
    *predictor = (*predictor + diff).clamp(-32768, 32767);
    *index = (*index + INDEX_STEPS[nibble as usize]).clamp(0, MAX_STEP_INDEX);
    *predictor as i16
}

/// DVI/Intel IMA ADPCM (WAV): 4-byte header per channel followed by interleaved 4-byte groups.
fn decode_dvi(block: &[u8], channels: usize, out: &mut Vec<f32>) {
    if block.len() < 4 * channels {
        return;
    }
    let frames = 1 + (block.len() - 4 * channels) * 2 / channels;
    let start = out.len();
    out.resize(start + frames * channels, 0.0);
    for channel in 0..channels {
        let header = &block[4 * channel..4 * channel + 4];
        let mut predictor = i16::from_le_bytes([header[0], header[1]]) as i32;
        let mut index = (header[2] as i32).min(MAX_STEP_INDEX);
        out[start + channel] = predictor as f32 / 32768.0;
        let mut frame = 1;
        let mut group = 4 * channels + 4 * channel;
        while group + 4 <= block.len() && frame < frames {
            for byte in &block[group..group + 4] {
                for nibble in [byte & 0xF, byte >> 4] {
                    if frame < frames {
                        out[start + frame * channels + channel] =
                            ima_nibble(nibble, &mut predictor, &mut index) as f32 / 32768.0;
                        frame += 1;
                    }
                }
            }
            group += 4 * channels;
        }
    }
}

fn ulaw(code: u8) -> f32 {
    let inverted = !code;
    let magnitude = ((((inverted & 0x0F) as i32) << 3) + 0x84) << ((inverted & 0x70) >> 4);
    (if inverted & 0x80 != 0 {
        0x84 - magnitude
    } else {
        magnitude - 0x84
    }) as f32
        / 32768.0
}

fn alaw(code: u8) -> f32 {
    let unmasked = code ^ 0x55;
    let mut magnitude = ((unmasked & 0x0F) as i32) << 4;
    let segment = (unmasked & 0x70) >> 4;
    match segment {
        0 => magnitude += 8,
        1 => magnitude += 0x108,
        _ => magnitude = (magnitude + 0x108) << (segment - 1),
    }
    (if unmasked & 0x80 != 0 { magnitude } else { -magnitude }) as f32 / 32768.0
}

/// Extracts the 24-byte ALAC configuration record from an ALAC magic cookie.
fn alac_config(cookie: &[u8]) -> Vec<u8> {
    if cookie.len() == ALAC_CONFIG_SIZE || cookie.len() == ALAC_CONFIG_SIZE * 2 {
        return cookie.to_vec();
    }
    for at in 4..cookie.len().saturating_sub(4) {
        if &cookie[at..at + 4] == b"alac"
            && u32::from_be_bytes(cookie[at - 4..at].try_into().unwrap()) == 36
            && cookie.len() >= at + 32
        {
            return cookie[at + 8..at + 32].to_vec();
        }
    }
    cookie[cookie.len().saturating_sub(ALAC_CONFIG_SIZE)..].to_vec()
}
