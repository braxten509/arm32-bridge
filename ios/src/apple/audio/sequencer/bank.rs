//! A loaded sampler instrument: zones of sample data, each for a range of keys and velocities.
//!
//! Made from audio files here, or from a sound bank by `super::{soundfont, dls}`; played by
//! `super::synth`. Uses `crate::apple::audio::sound::music_decode` to decode audio files.
//!
//! Main parts, in order: `Zone` and how it gives samples, `Bank`, then loading audio files.

use std::sync::Arc;

use crate::apple::audio::sound::music_decode::{self, Source};

const MIDDLE_NOTE: f64 = 60.0;
/// Half a minute of stereo sound, the most kept of one audio file.
const MOST_FILE_SAMPLES: usize = 48_000 * 2 * 30;

#[derive(Clone)]
pub(super) struct Zone {
    /// Interleaved stereo.
    pub(super) data: Arc<Vec<f32>>,
    /// The frames of `data` that belong to this zone.
    pub(super) start: usize,
    pub(super) end: usize,
    /// The frames that repeat, when the zone loops.
    pub(super) repeat: Option<(usize, usize)>,
    /// Whether the repeating stops when the key is let go, so that the rest is heard.
    pub(super) until_released: bool,
    pub(super) rate: f64,
    /// The note at which the sample sounds as recorded.
    pub(super) root: f64,
    pub(super) tune_cents: f64,
    /// How many semitones one key is, as a share: 1 for a normal instrument, 0 for a drum.
    pub(super) key_tracking: f64,
    pub(super) keys: (u8, u8),
    pub(super) velocities: (u8, u8),
    pub(super) pan: f32,
    pub(super) gain: f32,
    /// Seconds to fade in and out.
    pub(super) attack: f64,
    pub(super) release: f64,
}

impl Zone {
    /// A zone that plays all of `data` on every key.
    pub(super) fn whole(data: Vec<f32>, rate: f64) -> Zone {
        let frames = data.len() / 2;
        Zone {
            data: Arc::new(data),
            start: 0,
            end: frames,
            repeat: None,
            until_released: false,
            rate,
            root: MIDDLE_NOTE,
            tune_cents: 0.0,
            key_tracking: 1.0,
            keys: (0, 127),
            velocities: (0, 127),
            pan: 0.0,
            gain: 0.5,
            attack: 0.008,
            release: 0.14,
        }
    }

    /// How many of the zone's frames pass in one output frame at `rate`, for a pitch of
    /// `semitones` on the key scale.
    pub(super) fn ratio(&self, semitones: f64, rate: f64) -> f64 {
        let away = (semitones - self.root) * self.key_tracking + self.tune_cents / 100.0;
        2f64.powf(away / 12.0) * self.rate / rate
    }

    /// The stereo sample at `position` frames into the zone, which then moves on by `ratio`;
    /// `None` once the sound is over.
    pub(super) fn sample(&self, position: &mut f64, ratio: f64, releasing: bool) -> Option<[f32; 2]> {
        let end = self.end.min(self.data.len() / 2);
        let length = end.checked_sub(self.start)?;
        let repeat = self
            .repeat
            .filter(|_| !(releasing && self.until_released))
            .filter(|&(from, to)| from >= self.start && to <= end && to > from);
        if let Some((from, to)) = repeat {
            let (from, to) = ((from - self.start) as f64, (to - self.start) as f64);
            if *position >= to {
                *position = from + (*position - from) % (to - from);
            }
        }
        let first = *position as usize;
        if first >= length {
            return None;
        }
        let second = match repeat {
            Some((from, to)) if first + 1 >= to - self.start => from - self.start,
            _ => (first + 1).min(length - 1),
        };
        let part = (*position - first as f64) as f32;
        *position += ratio;
        Some(std::array::from_fn(|side| {
            let here = self.data[(self.start + first) * 2 + side];
            let there = self.data[(self.start + second) * 2 + side];
            here * (1.0 - part) + there * part
        }))
    }
}

/// One instrument.
pub struct Bank {
    pub(super) zones: Vec<Arc<Zone>>,
}

impl Bank {
    /// The zones that answer a key pressed with a velocity; several of them sound together.
    pub(super) fn zones(&self, note: u8, velocity: u8) -> impl Iterator<Item = &Arc<Zone>> {
        self.zones.iter().filter(move |zone| {
            (zone.keys.0..=zone.keys.1).contains(&note) && (zone.velocities.0..=zone.velocities.1).contains(&velocity)
        })
    }
}

/// The note a file name ends with, such as "Piano C#4".
fn note_in_name(path: &str) -> Option<u8> {
    let name = std::path::Path::new(path).file_stem()?.to_str()?;
    let word = name.rsplit([' ', '_', '-']).next()?.to_ascii_uppercase();
    let octave_at = word.find(|letter: char| letter.is_ascii_digit())?;
    let (note, octave) = word.split_at(octave_at);
    let step = match note {
        "C" => 0,
        "C#" | "DB" => 1,
        "D" => 2,
        "D#" | "EB" => 3,
        "E" => 4,
        "F" => 5,
        "F#" | "GB" => 6,
        "G" => 7,
        "G#" | "AB" => 8,
        "A" => 9,
        "A#" | "BB" => 10,
        "B" => 11,
        _ => return None,
    };
    let number = (octave.parse::<i32>().ok()? + 1) * 12 + step;
    u8::try_from(number).ok().filter(|&number| number < 128)
}

/// Loads audio files as one instrument; any file that cannot be read fails the whole load.
///
/// Each file is a zone around its note, taken from its name or else counted up from middle C.
pub(super) fn from_audio_files(paths: &[String]) -> Result<Bank, String> {
    let mut zones = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        let (mut opened, rate) = music_decode::open(&Source::File(path.clone()))
            .map_err(|_| format!("The audio file {path} could not be read."))?;
        let mut decoded = Vec::new();
        while let Some(chunk) = music_decode::decode_packet(&mut opened) {
            decoded.extend_from_slice(&chunk);
            if decoded.len() > MOST_FILE_SAMPLES {
                break;
            }
        }
        if decoded.len() < 4 {
            return Err(format!("The audio file {path} holds no sound."));
        }
        let mut zone = Zone::whole(decoded, rate);
        let counted = (MIDDLE_NOTE as usize + index).min(127) as u8;
        zone.root = f64::from(note_in_name(path).unwrap_or(counted));
        zones.push(zone);
    }
    if zones.is_empty() {
        return Err("No audio file was given.".to_string());
    }
    // Neighbouring roots share the keys between them.
    zones.sort_by(|first, second| first.root.total_cmp(&second.root));
    let roots: Vec<u8> = zones.iter().map(|zone| zone.root as u8).collect();
    for (index, zone) in zones.iter_mut().enumerate() {
        let low = match index {
            0 => 0,
            _ => (roots[index - 1] + roots[index]) / 2 + 1,
        };
        let high = roots.get(index + 1).map_or(127, |&next| (roots[index] + next) / 2);
        zone.keys = (low, high);
    }
    Ok(Bank {
        zones: zones.into_iter().map(Arc::new).collect(),
    })
}
