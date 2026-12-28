//! The encoders an `AVAudioConverter` can write packets with: Apple Lossless and AAC.
//!
//! Used by `super::compressed_converter` and by recordings (`audio::microphone::encode`). Uses `super::alac_encoder` for Apple Lossless and the
//! phone's own AAC encoder through `crate::apple::media::video_toolbox::sound_encoder`; a PC test
//! build has no AAC encoder and says so.
//!
//! Main parts, in order: `Packets`, `PacketEncoder` with its makers, feeding and finishing.

use std::collections::VecDeque;

use super::alac_encoder::AlacEncoder;
use crate::apple::audio::audio_file::{audio_specific_config, four, Asbd};
use crate::apple::media::video_toolbox::sound_encoder::{SoundEncoder, SoundSettings, PACKET_FRAMES};

pub(crate) const ALAC: u32 = four(b"alac");
pub(crate) const AAC: u32 = four(b"aac ");
/// The block Apple's lossless encoder writes unless a format says otherwise.
const ALAC_FRAMES: usize = 4096;
/// The most bytes one channel of one AAC packet may take.
const AAC_CHANNEL_BYTES: usize = 768;
/// The "kind" number of low complexity AAC.
const AAC_LOW_COMPLEXITY: u32 = 2;

/// Finished packets, each with its frame count when that differs from the format's.
pub(crate) type Packets = VecDeque<(Vec<u8>, u32)>;

pub(crate) enum PacketEncoder {
    Alac(AlacEncoder),
    Aac {
        encoder: SoundEncoder,
        rate: u32,
        channels: usize,
    },
}

impl PacketEncoder {
    /// The encoder for packets of `format`, or why this phone has none.
    pub(crate) fn new(format: &Asbd, bit_rate: u32) -> Result<PacketEncoder, String> {
        let rate = format.rate as u32;
        let channels = format.channels as usize;
        match format.format {
            ALAC => {
                // Apple's format flags say how many bits the sound had before packing.
                let depth = match format.flags {
                    1 => 16,
                    2 => 20,
                    3 => 24,
                    4 => 32,
                    _ if matches!(format.bits, 16 | 20 | 24 | 32) => format.bits,
                    _ => 16,
                };
                let frames = match format.frames_per_packet {
                    0 => ALAC_FRAMES,
                    frames => frames as usize,
                };
                AlacEncoder::new(rate, channels, depth, frames)
                    .map(PacketEncoder::Alac)
                    .ok_or_else(|| format!("Apple Lossless does not hold {channels} channels"))
            }
            AAC => {
                let settings = SoundSettings {
                    rate,
                    channels: channels as u16,
                    bit_rate,
                };
                SoundEncoder::new(settings).map(|encoder| PacketEncoder::Aac {
                    encoder,
                    rate,
                    channels,
                })
            }
            _ => Err("there is no encoder for this format".to_string()),
        }
    }

    /// The frames of each block `feed` takes.
    pub(crate) fn frames_per_packet(&self) -> usize {
        match self {
            PacketEncoder::Alac(encoder) => encoder.frame_length,
            PacketEncoder::Aac { .. } => PACKET_FRAMES,
        }
    }

    pub(crate) fn largest_packet(&self) -> usize {
        match self {
            PacketEncoder::Alac(encoder) => encoder.largest_packet(),
            PacketEncoder::Aac { channels, .. } => channels * AAC_CHANNEL_BYTES,
        }
    }

    /// The magic cookie a decoder of these packets needs.
    pub(crate) fn cookie(&self) -> Vec<u8> {
        match self {
            PacketEncoder::Alac(encoder) => encoder.cookie(),
            PacketEncoder::Aac { rate, channels, .. } => {
                audio_specific_config(AAC_LOW_COMPLEXITY, *rate, *channels as u32)
            }
        }
    }

    /// Takes one block of interleaved samples (the last one may be short).
    pub(crate) fn feed(&mut self, block: &[f32], out: &mut Packets) -> Result<(), String> {
        match self {
            PacketEncoder::Alac(encoder) => {
                let frames = block.len() / encoder.channels;
                if frames > 0 {
                    // A short last block says its own length in the packet description.
                    let short = if frames < encoder.frame_length {
                        frames as u32
                    } else {
                        0
                    };
                    out.push_back((encoder.packet(block), short));
                }
                Ok(())
            }
            PacketEncoder::Aac { encoder, .. } => {
                let sound: Vec<u8> = block
                    .iter()
                    .flat_map(|&value| ((value.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes())
                    .collect();
                out.extend(encoder.encode(&sound)?.into_iter().map(|packet| (packet, 0)));
                Ok(())
            }
        }
    }

    /// Gives the packets still inside once no more sound comes.
    pub(crate) fn finish(&mut self, out: &mut Packets) -> Result<(), String> {
        if let PacketEncoder::Aac { encoder, .. } = self {
            out.extend(encoder.finish()?.into_iter().map(|packet| (packet, 0)));
        }
        Ok(())
    }
}
