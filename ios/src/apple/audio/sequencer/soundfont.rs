//! Reads one preset of a SoundFont 2 (`.sf2`) sound bank as an instrument.
//!
//! Follows the public SoundFont 2.04 specification: keys, velocities, samples, loops, tuning, pan,
//! level and the volume envelope's attack and release. Filters and modulators are not read.
//! Used by `super::sampler`. Uses `super::{bank, riff}`.
//!
//! Main parts, in order: record sizes and generators, zones of a preset or instrument, `load`.

use std::collections::HashMap;
use std::sync::Arc;

use super::bank::{Bank, Zone};
use super::riff::{chunks, short, word};

const PRESET_RECORD: usize = 38;
const INSTRUMENT_RECORD: usize = 22;
const SAMPLE_RECORD: usize = 46;
const BAG_RECORD: usize = 4;
const GENERATOR_RECORD: usize = 4;
/// The bank number of drum kits.
const DRUM_BANK: u16 = 128;

// Generator numbers from the specification.
const START_OFFSET: u16 = 0;
const END_OFFSET: u16 = 1;
const LOOP_START_OFFSET: u16 = 2;
const LOOP_END_OFFSET: u16 = 3;
const START_COARSE: u16 = 4;
const END_COARSE: u16 = 12;
const PAN: u16 = 17;
const ATTACK: u16 = 34;
const RELEASE: u16 = 38;
const INSTRUMENT: u16 = 41;
const KEY_RANGE: u16 = 43;
const VELOCITY_RANGE: u16 = 44;
const LOOP_START_COARSE: u16 = 45;
const ATTENUATION: u16 = 48;
const LOOP_END_COARSE: u16 = 50;
const COARSE_TUNE: u16 = 51;
const FINE_TUNE: u16 = 52;
const SAMPLE: u16 = 53;
const SAMPLE_MODES: u16 = 54;
const SCALE_TUNING: u16 = 56;
const ROOT_KEY: u16 = 58;
const COARSE_STEP: i64 = 32_768;

struct Tables<'data> {
    samples: &'data [u8],
    presets: &'data [u8],
    preset_bags: &'data [u8],
    preset_generators: &'data [u8],
    instruments: &'data [u8],
    instrument_bags: &'data [u8],
    instrument_generators: &'data [u8],
    sample_headers: &'data [u8],
}

fn tables(file: &[u8]) -> Option<Tables<'_>> {
    if file.get(0..4)? != b"RIFF" || file.get(8..12)? != b"sfbk" {
        return None;
    }
    let mut found: HashMap<[u8; 4], &[u8]> = HashMap::new();
    for list in chunks(&file[12..]).filter(|chunk| chunk.0 == *b"LIST") {
        found.extend(chunks(list.1.get(4..)?));
    }
    let take = |name: &[u8; 4]| found.get(name).copied();
    Some(Tables {
        samples: take(b"smpl")?,
        presets: take(b"phdr")?,
        preset_bags: take(b"pbag")?,
        preset_generators: take(b"pgen")?,
        instruments: take(b"inst")?,
        instrument_bags: take(b"ibag")?,
        instrument_generators: take(b"igen")?,
        sample_headers: take(b"shdr")?,
    })
}

/// The generators of one zone; amounts are the raw 16 bits.
type Generators = HashMap<u16, u16>;

/// The zones of the preset or instrument whose bags run from `first` to `last`, each with the
/// global zone's generators under its own, and only those that end in `link`.
fn zones_of(bags: &[u8], generators: &[u8], first: usize, last: usize, link: u16) -> Vec<Generators> {
    let mut global = Generators::new();
    let mut zones = Vec::new();
    for bag in first..last {
        let start = usize::from(short(bags, bag * BAG_RECORD).unwrap_or(0));
        let end = usize::from(short(bags, (bag + 1) * BAG_RECORD).unwrap_or(0));
        let own: Generators = (start..end)
            .filter_map(|index| {
                let at = index * GENERATOR_RECORD;
                Some((short(generators, at)?, short(generators, at + 2)?))
            })
            .collect();
        if own.contains_key(&link) {
            let mut zone = global.clone();
            zone.extend(own);
            zones.push(zone);
        } else if bag == first {
            global = own;
        }
    }
    zones
}

fn signed(zone: &Generators, generator: u16) -> i64 {
    zone.get(&generator).map_or(0, |&amount| i64::from(amount as i16))
}

/// The low and high ends of a range generator.
fn range(zone: &Generators, generator: u16) -> (u8, u8) {
    zone.get(&generator)
        .map_or((0, 127), |&amount| (amount as u8, (amount >> 8) as u8))
}

fn overlap(first: (u8, u8), second: (u8, u8)) -> Option<(u8, u8)> {
    let both = (first.0.max(second.0), first.1.min(second.1));
    (both.0 <= both.1).then_some(both)
}

/// Seconds from "timecents", the specification's logarithm of time.
fn seconds(timecents: i64) -> f64 {
    2f64.powf(timecents.clamp(-12_000, 8000) as f64 / 1200.0)
}

/// Where the preset with this bank and program starts among the preset records.
fn find_preset(presets: &[u8], bank: u16, program: u8) -> Option<usize> {
    let count = (presets.len() / PRESET_RECORD).checked_sub(1)?;
    (0..count).find(|index| {
        let at = index * PRESET_RECORD;
        short(presets, at + 20) == Some(u16::from(program)) && short(presets, at + 22) == Some(bank)
    })
}

/// The instrument of one preset. `drums` and `bank` are what the MIDI bank numbers ask for.
pub(super) fn load(file: &[u8], drums: bool, bank: u8, program: u8) -> Option<Bank> {
    let tables = tables(file)?;
    let wanted = if drums { DRUM_BANK } else { u16::from(bank) };
    let preset = find_preset(tables.presets, wanted, program)
        .or_else(|| find_preset(tables.presets, if drums { DRUM_BANK } else { 0 }, program))?;
    let bags_at =
        |records: &[u8], size: usize, field: usize, index: usize| short(records, index * size + field).map(usize::from);
    let mut cache: HashMap<usize, Arc<Vec<f32>>> = HashMap::new();
    let mut zones = Vec::new();
    let first = bags_at(tables.presets, PRESET_RECORD, 24, preset)?;
    let last = bags_at(tables.presets, PRESET_RECORD, 24, preset + 1)?;
    for outer in zones_of(tables.preset_bags, tables.preset_generators, first, last, INSTRUMENT) {
        let instrument = usize::from(*outer.get(&INSTRUMENT)?);
        let first = bags_at(tables.instruments, INSTRUMENT_RECORD, 20, instrument)?;
        let last = bags_at(tables.instruments, INSTRUMENT_RECORD, 20, instrument + 1)?;
        for inner in zones_of(
            tables.instrument_bags,
            tables.instrument_generators,
            first,
            last,
            SAMPLE,
        ) {
            let keys = overlap(range(&outer, KEY_RANGE), range(&inner, KEY_RANGE));
            let velocities = overlap(range(&outer, VELOCITY_RANGE), range(&inner, VELOCITY_RANGE));
            let (Some(keys), Some(velocities)) = (keys, velocities) else {
                continue;
            };
            let index = usize::from(*inner.get(&SAMPLE)?);
            if let Some(mut zone) = zone(&tables, &mut cache, index, &inner, &outer) {
                zone.keys = keys;
                zone.velocities = velocities;
                zones.push(Arc::new(zone));
            }
        }
    }
    (!zones.is_empty()).then_some(Bank { zones })
}

/// One sample with its instrument generators, which the preset's add to.
fn zone(
    tables: &Tables,
    cache: &mut HashMap<usize, Arc<Vec<f32>>>,
    sample: usize,
    inner: &Generators,
    outer: &Generators,
) -> Option<Zone> {
    let header = tables
        .sample_headers
        .get(sample * SAMPLE_RECORD..(sample + 1) * SAMPLE_RECORD)?;
    let start = i64::from(word(header, 20)?);
    let end = i64::from(word(header, 24)?);
    let loop_start = i64::from(word(header, 28)?);
    let loop_end = i64::from(word(header, 32)?);
    let rate = f64::from(word(header, 36)?.max(1));
    let pitch = header[40];
    let correction = f64::from(header[41] as i8);

    let moved = |fine: u16, coarse: u16| signed(inner, fine) + signed(inner, coarse) * COARSE_STEP;
    let total = (tables.samples.len() / 2) as i64;
    let from = (start + moved(START_OFFSET, START_COARSE)).clamp(0, total) as usize;
    let to = (end + moved(END_OFFSET, END_COARSE)).clamp(from as i64, total) as usize;
    let data = Arc::clone(cache.entry(from).or_insert_with(|| {
        let samples = tables.samples[from * 2..to * 2]
            .chunks_exact(2)
            .flat_map(|pair| [f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0; 2])
            .collect();
        Arc::new(samples)
    }));
    let mut zone = Zone::whole(Vec::new(), rate);
    zone.end = (to - from).min(data.len() / 2);
    zone.data = data;

    let sum = |generator: u16| signed(inner, generator) + signed(outer, generator);
    let repeat_from = loop_start + moved(LOOP_START_OFFSET, LOOP_START_COARSE) - from as i64;
    let repeat_to = loop_end + moved(LOOP_END_OFFSET, LOOP_END_COARSE) - from as i64;
    let mode = inner.get(&SAMPLE_MODES).copied().unwrap_or(0) & 3;
    if (mode == 1 || mode == 3) && repeat_from >= 0 && repeat_to > repeat_from {
        zone.repeat = Some((repeat_from as usize, repeat_to as usize));
        zone.until_released = mode == 3;
    }
    let root = inner
        .get(&ROOT_KEY)
        .map(|&amount| amount as i16)
        .filter(|&key| (0..128).contains(&key));
    zone.root = root.map_or(f64::from(if pitch < 128 { pitch } else { 60 }), f64::from);
    zone.tune_cents = correction + sum(COARSE_TUNE) as f64 * 100.0 + sum(FINE_TUNE) as f64;
    let scale = inner.get(&SCALE_TUNING).map_or(100, |&amount| amount);
    zone.key_tracking = f64::from(scale) / 100.0;
    zone.pan = (sum(PAN) as f32 / 500.0).clamp(-1.0, 1.0);
    // Attenuation is in tenths of a decibel.
    zone.gain = 0.5 * 10f32.powf(-(sum(ATTENUATION).clamp(0, 1440) as f32) / 200.0);
    let envelope = |generator: u16| {
        let own = inner
            .get(&generator)
            .map_or(-12_000, |&amount| i64::from(amount as i16));
        seconds(own + signed(outer, generator))
    };
    zone.attack = envelope(ATTACK);
    zone.release = envelope(RELEASE);
    Some(zone)
}
