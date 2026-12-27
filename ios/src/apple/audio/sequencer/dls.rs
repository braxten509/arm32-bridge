//! Reads one instrument of a Downloadable Sounds (`.dls`) sound bank.
//!
//! Follows the public DLS level 1 and 2 specifications: regions, their waves, tuning, loops,
//! level, and the volume envelope's attack and release. Filters and modulators are not read.
//! Used by `super::sampler`. Uses `super::{bank, riff}`.
//!
//! Main parts, in order: lists, waves, envelope connections, then `load`.

use std::sync::Arc;

use super::bank::{Bank, Zone};
use super::riff::{chunks, short, word};

/// The bit of an instrument's bank that marks a drum kit.
const DRUM_FLAG: u32 = 1 << 31;
const CONNECTION_RECORD: usize = 12;
/// Destinations of the volume envelope's attack and release times.
const ATTACK_TIME: u16 = 0x0206;
const RELEASE_TIME: u16 = 0x0209;
const WAVE_FORMAT_PCM: u16 = 1;
/// `lAttenuation` counts 655360ths of a decibel.
const GAIN_UNITS_PER_DECIBEL: f32 = 655_360.0;

/// The bodies of the `LIST` chunks of one kind.
fn lists<'data>(data: &'data [u8], kind: &'static [u8; 4]) -> impl Iterator<Item = &'data [u8]> {
    chunks(data).filter_map(move |(name, body)| {
        let matches = name == *b"LIST" && body.get(0..4) == Some(kind);
        matches.then(|| &body[4..])
    })
}

fn chunk<'data>(data: &'data [u8], wanted: &[u8; 4]) -> Option<&'data [u8]> {
    chunks(data).find(|(name, _)| name == wanted).map(|(_, body)| body)
}

/// A wave of the pool: its sound, and the sample settings it brings along.
struct Wave<'data> {
    zone: Zone,
    settings: Option<&'data [u8]>,
}

fn wave(data: &[u8]) -> Option<Wave<'_>> {
    let format = chunk(data, b"fmt ")?;
    let channels = usize::from(short(format, 2)?.max(1));
    let rate = word(format, 4)?.max(1);
    let bits = short(format, 14)?;
    if short(format, 0)? != WAVE_FORMAT_PCM || (bits != 8 && bits != 16) {
        return None;
    }
    let body = chunk(data, b"data")?;
    let values: Vec<f32> = match bits {
        8 => body.iter().map(|&byte| (f32::from(byte) - 128.0) / 128.0).collect(),
        _ => body
            .chunks_exact(2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect(),
    };
    let stereo = values
        .chunks_exact(channels)
        .flat_map(|frame| [frame[0], frame[usize::from(channels > 1)]])
        .collect();
    Some(Wave {
        zone: Zone::whole(stereo, f64::from(rate)),
        settings: chunk(data, b"wsmp"),
    })
}

/// Applies a `wsmp` chunk: the root note, fine tuning, level and loop.
fn apply_settings(zone: &mut Zone, settings: &[u8]) -> Option<()> {
    let size = word(settings, 0)? as usize;
    zone.root = f64::from(short(settings, 4)?.min(127));
    zone.tune_cents = f64::from(short(settings, 6)? as i16);
    let level = word(settings, 8)? as i32 as f32 / GAIN_UNITS_PER_DECIBEL;
    zone.gain = 0.5 * 10f32.powf(level.clamp(-96.0, 12.0) / 20.0);
    if word(settings, 16)? > 0 {
        // Each loop record: its size, kind, start and length.
        let kind = word(settings, size + 4)?;
        let start = word(settings, size + 8)? as usize;
        let length = word(settings, size + 12)? as usize;
        zone.repeat = Some((start, start.checked_add(length)?));
        zone.until_released = kind != 0;
    }
    Some(())
}

/// Sets the envelope times that a list of articulation connections gives.
fn apply_articulation(zone: &mut Zone, data: &[u8]) {
    for list in chunks(data).filter(|(name, _)| name == b"LIST") {
        for (name, body) in chunks(list.1.get(4..).unwrap_or(&[])) {
            if name != *b"art1" && name != *b"art2" {
                continue;
            }
            let (Some(size), Some(count)) = (word(body, 0), word(body, 4)) else {
                continue;
            };
            for index in 0..count as usize {
                let at = size as usize + index * CONNECTION_RECORD;
                let (Some(source), Some(destination), Some(scale)) =
                    (short(body, at), short(body, at + 4), word(body, at + 8))
                else {
                    break;
                };
                if source != 0 {
                    continue;
                }
                // The scale is a time in 65536ths of "timecents".
                let seconds = 2f64.powf(f64::from(scale as i32) / (65536.0 * 1200.0)).min(100.0);
                match destination {
                    ATTACK_TIME => zone.attack = seconds,
                    RELEASE_TIME => zone.release = seconds,
                    _ => {}
                }
            }
        }
    }
}

/// The instrument with this bank and program; drum kits are marked apart.
pub(super) fn load(file: &[u8], drums: bool, bank: u8, program: u8) -> Option<Bank> {
    if file.get(0..4)? != b"RIFF" || file.get(8..12)? != b"DLS " {
        return None;
    }
    let body = &file[12..];
    let instruments = lists(body, b"lins").next()?;
    let find = |bank: u32| {
        lists(instruments, b"ins ").find(|instrument| {
            chunk(instrument, b"insh").is_some_and(|header| {
                let locale = word(header, 4).unwrap_or(u32::MAX);
                (locale & DRUM_FLAG != 0) == drums
                    && locale & 0x7F == bank
                    && word(header, 8) == Some(u32::from(program))
            })
        })
    };
    let instrument = find(u32::from(bank)).or_else(|| find(0))?;
    // The pool table lists where each wave starts in the wave pool.
    let table = chunk(body, b"ptbl")?;
    let pool = lists(body, b"wvpl").next()?;
    let table_start = word(table, 0)? as usize;
    let mut zones = Vec::new();
    let regions = lists(instrument, b"lrgn").next()?;
    for region in lists(regions, b"rgn ").chain(lists(regions, b"rgn2")) {
        let header = chunk(region, b"rgnh")?;
        let link = chunk(region, b"wlnk")?;
        let index = word(link, 8)? as usize;
        let offset = word(table, table_start + index * 4)? as usize;
        let (_, list) = chunks(pool.get(offset..)?).next()?;
        let Some(mut wave) = wave(list.get(4..)?) else {
            continue;
        };
        if let Some(settings) = chunk(region, b"wsmp").or(wave.settings) {
            apply_settings(&mut wave.zone, settings);
        }
        apply_articulation(&mut wave.zone, instrument);
        apply_articulation(&mut wave.zone, region);
        let narrow = |at: usize| Some(short(header, at)?.min(127) as u8);
        wave.zone.keys = (narrow(0)?, narrow(2)?);
        wave.zone.velocities = (narrow(4)?, narrow(6)?);
        zones.push(Arc::new(wave.zone));
    }
    (!zones.is_empty()).then_some(Bank { zones })
}
