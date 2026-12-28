//! Turns recorded samples into the bytes of a recording's format.
//!
//! Used by audio queue input and by `AVAudioRecorder`. Uses `audio_queue` for plain samples and
//! `engine::packet_encoders` for Apple Lossless and AAC; µ-law, A-law and IMA4 are made here from their
//! open descriptions (ITU-T G.711, IMA ADPCM).
//!
//! Main parts, in order: `Encoded`, `Encoder`, and the two companding laws and IMA4.

use crate::apple::audio::audio_file::{self, four, Asbd, LPCM};
use crate::apple::audio::audio_queue;
use crate::apple::audio::engine::packet_encoders::{PacketEncoder, Packets};

const ULAW: u32 = four(b"ulaw");
const ALAW: u32 = four(b"alaw");
const IMA4: u32 = four(b"ima4");
const AAC: u32 = four(b"aac ");
const ALAC: u32 = four(b"alac");
const IMA4_FRAMES: usize = 64;
const IMA4_CHANNEL_BYTES: usize = 34;
const AAC_BITS_PER_CHANNEL: u32 = 64_000;

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107,
    118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963,
    1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894,
    6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];
const IMA_INDEX_STEPS: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// Bytes made of some samples, cut into packets.
#[derive(Default)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    /// The size and frames of each packet; empty when all packets are alike (`Encoder::fixed`).
    pub packets: Vec<(usize, u32)>,
}

enum Kind {
    Plain,
    Ulaw,
    Alaw,
    /// The predictor and step of each channel go on from packet to packet.
    Ima4(Vec<(i32, i32)>),
    Packed(PacketEncoder),
}

/// Makes a format's bytes from interleaved samples at its rate and channels.
pub struct Encoder {
    format: Asbd,
    kind: Kind,
    /// Samples still short of a whole packet.
    kept: Vec<f32>,
}

impl Encoder {
    /// The encoder for `format`, or `None` when this phone can't make it.
    pub fn new(format: &Asbd, bit_rate: u32) -> Option<Encoder> {
        let channels = format.channels as usize;
        if channels == 0 {
            return None;
        }
        let kind = match format.format {
            LPCM if audio_queue::pcm_supported(format) => Kind::Plain,
            ULAW => Kind::Ulaw,
            ALAW => Kind::Alaw,
            IMA4 => Kind::Ima4(vec![(0, 0); channels]),
            AAC | ALAC => {
                let bit_rate = match bit_rate {
                    0 => AAC_BITS_PER_CHANNEL * format.channels,
                    chosen => chosen,
                };
                match PacketEncoder::new(format, bit_rate) {
                    Ok(made) => Kind::Packed(made),
                    Err(reason) => {
                        crate::log!("recording: {reason}");
                        return None;
                    }
                }
            }
            _ => return None,
        };
        Some(Encoder {
            format: *format,
            kind,
            kept: Vec::new(),
        })
    }

    /// The bytes and frames of one packet when all are alike.
    pub fn fixed(&self) -> Option<(usize, u32)> {
        let channels = self.format.channels as usize;
        match self.kind {
            Kind::Plain => Some((self.format.bytes_per_frame.max(1) as usize, 1)),
            Kind::Ulaw | Kind::Alaw => Some((channels, 1)),
            Kind::Ima4(_) => Some((IMA4_CHANNEL_BYTES * channels, IMA4_FRAMES as u32)),
            Kind::Packed(_) => None,
        }
    }

    /// Apple's format description of what is made.
    pub fn format(&self) -> Asbd {
        let mut format = self.format;
        match &self.kind {
            Kind::Plain => {}
            Kind::Ulaw | Kind::Alaw => {
                format = audio_file::pcm(format.rate, format.channels, 8, false, false);
                format.format = self.format.format;
                format.flags = 0;
            }
            Kind::Ima4(_) => {
                format.flags = 0;
                format.bits = 0;
                format.bytes_per_frame = 0;
                format.frames_per_packet = IMA4_FRAMES as u32;
                format.bytes_per_packet = (IMA4_CHANNEL_BYTES * format.channels as usize) as u32;
            }
            Kind::Packed(packed) => {
                format.bits = 0;
                format.bytes_per_frame = 0;
                format.bytes_per_packet = 0;
                format.frames_per_packet = packed.frames_per_packet() as u32;
            }
        }
        format
    }

    /// The most bytes one packet may take.
    pub fn largest_packet(&self) -> usize {
        match (&self.kind, self.fixed()) {
            (Kind::Packed(packed), _) => packed.largest_packet(),
            (_, fixed) => fixed.map_or(0, |(bytes, _)| bytes),
        }
    }

    /// The setup bytes a decoder needs.
    pub fn cookie(&self) -> Vec<u8> {
        match &self.kind {
            Kind::Packed(packed) => packed.cookie(),
            _ => Vec::new(),
        }
    }

    /// Takes interleaved samples and gives the packets that are full.
    pub fn encode(&mut self, samples: &[f32]) -> Encoded {
        let channels = self.format.channels as usize;
        let mut made = Encoded::default();
        match &mut self.kind {
            Kind::Plain => {
                let stride = self.format.bytes_per_frame.max(1) as usize;
                made.bytes = vec![0; samples.len() / channels * stride];
                audio_queue::write_pcm(samples, &self.format, &mut made.bytes);
            }
            Kind::Ulaw => made.bytes = samples.iter().map(|&value| ulaw(narrow(value))).collect(),
            Kind::Alaw => made.bytes = samples.iter().map(|&value| alaw(narrow(value))).collect(),
            Kind::Ima4(states) => {
                self.kept.extend_from_slice(samples);
                let whole = IMA4_FRAMES * channels;
                let mut used = 0;
                while self.kept.len() - used >= whole {
                    ima4_packet(&self.kept[used..used + whole], states, &mut made.bytes);
                    used += whole;
                }
                self.kept.drain(..used);
            }
            Kind::Packed(packed) => {
                self.kept.extend_from_slice(samples);
                let whole = packed.frames_per_packet() * channels;
                let frames = packed.frames_per_packet() as u32;
                let mut out = Packets::new();
                let mut used = 0;
                while self.kept.len() - used >= whole {
                    if let Err(reason) = packed.feed(&self.kept[used..used + whole], &mut out) {
                        crate::log!("recording: {reason}");
                    }
                    used += whole;
                }
                self.kept.drain(..used);
                gather(out, frames, &mut made);
            }
        }
        made
    }

    /// What is still inside once no more samples come.
    pub fn finish(&mut self) -> Encoded {
        let mut made = Encoded::default();
        let channels = self.format.channels as usize;
        match &mut self.kind {
            Kind::Ima4(states) if !self.kept.is_empty() => {
                self.kept.resize(IMA4_FRAMES * channels, 0.0);
                ima4_packet(&self.kept, states, &mut made.bytes);
            }
            Kind::Packed(packed) => {
                let frames = packed.frames_per_packet() as u32;
                let mut out = Packets::new();
                let left = std::mem::take(&mut self.kept);
                let done = if left.is_empty() {
                    Ok(())
                } else {
                    packed.feed(&left, &mut out)
                };
                if let Err(reason) = done.and_then(|()| packed.finish(&mut out)) {
                    crate::log!("recording: {reason}");
                }
                gather(out, frames, &mut made);
            }
            _ => {}
        }
        self.kept.clear();
        made
    }
}

fn gather(packets: Packets, frames: u32, made: &mut Encoded) {
    for (packet, short) in packets {
        let frames = if short == 0 { frames } else { short };
        made.packets.push((packet.len(), frames));
        made.bytes.extend_from_slice(&packet);
    }
}

fn narrow(value: f32) -> i32 {
    (value.clamp(-1.0, 1.0) * 32767.0).round() as i32
}

/// G.711 µ-law.
fn ulaw(sample: i32) -> u8 {
    const BIAS: i32 = 0x84;
    const MOST: i32 = 32_635;
    let sign = if sample < 0 { 0x80 } else { 0 };
    let magnitude = sample.abs().min(MOST) + BIAS;
    let exponent = (31 - (magnitude as u32).leading_zeros() as i32) - 7;
    let mantissa = (magnitude >> (exponent + 3)) & 0x0F;
    !(sign | (exponent << 4) | mantissa) as u8
}

/// G.711 A-law.
fn alaw(sample: i32) -> u8 {
    let sign = if sample >= 0 { 0x80 } else { 0 };
    let magnitude = sample.abs().min(32_767);
    let (exponent, mantissa) = if magnitude < 256 {
        (0, magnitude >> 4)
    } else {
        let exponent = (31 - (magnitude as u32).leading_zeros() as i32) - 7;
        (exponent, (magnitude >> (exponent + 3)) & 0x0F)
    };
    ((sign | (exponent << 4) | mantissa) ^ 0x55) as u8
}

/// One Apple IMA4 packet: for each channel a header of predictor and step, then 64 half bytes.
fn ima4_packet(samples: &[f32], states: &mut [(i32, i32)], out: &mut Vec<u8>) {
    let channels = states.len();
    for (channel, (predictor, index)) in states.iter_mut().enumerate() {
        // The header holds only the upper nine bits, and the decoder starts from those.
        let kept = *predictor & !0x7F;
        out.extend_from_slice(&(((kept as u16) & 0xFF80) | (*index as u16 & 0x7F)).to_be_bytes());
        *predictor = kept;
        let mut byte = 0u8;
        for frame in 0..IMA4_FRAMES {
            let wanted = narrow(samples[frame * channels + channel]);
            let step = IMA_STEPS[*index as usize];
            let mut difference = wanted - *predictor;
            let mut code = 0;
            if difference < 0 {
                code = 8;
                difference = -difference;
            }
            let mut change = step >> 3;
            for (bit, part) in [(4, step), (2, step >> 1), (1, step >> 2)] {
                if difference >= part {
                    code |= bit;
                    difference -= part;
                    change += part;
                }
            }
            let change = if code & 8 != 0 { -change } else { change };
            *predictor = (*predictor + change).clamp(-32768, 32767);
            *index = (*index + IMA_INDEX_STEPS[code as usize]).clamp(0, 88);
            if frame % 2 == 0 {
                byte = code as u8;
            } else {
                out.push(byte | ((code as u8) << 4));
            }
        }
    }
}
