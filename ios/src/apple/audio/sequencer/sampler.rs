//! `AVAudioUnitSampler` and `AVAudioUnitMIDIInstrument`: their units, note calls and loading.
//!
//! Used by the engine's graph (which renders the units that are its nodes), by `super::playback`,
//! by `crate::apple::audio::audio_units`, and by `super::advance_and_mix` for the units no graph
//! renders. Uses `super::{bank, dls, soundfont, synth}`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::services::extras` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: the unit table, sending MIDI, mixing, `register`, note methods, loading.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};

use super::bank::{self, Bank};
use super::synth::{Action, Settings, Unit};
use super::{dls, soundfont};
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `kAUSampler_DefaultPercussionBankMSB`.
const PERCUSSION_BANK: u8 = 0x78;
const ERROR_DOMAIN: &str = "com.apple.coreaudio.avfaudio";
const FILE_NOT_FOUND: isize = -43;
/// `kAudioUnitErr_InvalidFile`.
const INVALID_FILE: isize = -10871;

/// The units by their object; the key 0 is the built-in synth of tracks with no destination.
static UNITS: Mutex<Option<HashMap<Id, Arc<Unit>>>> = Mutex::new(None);

fn units() -> MutexGuard<'static, Option<HashMap<Id, Arc<Unit>>>> {
    UNITS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn lookup(id: Id) -> Arc<Unit> {
    let mut table = units();
    let unit = table
        .get_or_insert_with(HashMap::new)
        .entry(id)
        .or_insert_with(Unit::new);
    Arc::clone(unit)
}

/// The unit of `id`, which goes when the object does.
pub(super) fn unit_for(id: Id) -> Arc<Unit> {
    let unit = lookup(id);
    if id != 0 && !counted::is_tracked(id) {
        counted::track(id, forget);
    }
    unit
}

/// The unit a sequencer schedules on: an engine's node or the built-in synth already has one.
pub(super) fn unit_for_scheduled(id: Id) -> Arc<Unit> {
    unit_for(id)
}

/// The unit of a sampler that is a node of an engine, which renders it and forgets it.
pub(crate) fn graph_unit(id: Id) -> Arc<Unit> {
    let unit = lookup(id);
    unit.in_graph.store(true, Ordering::Release);
    unit
}

pub(crate) fn forget(id: Id) {
    let removed = units().as_mut().and_then(|table| table.remove(&id));
    drop(removed);
}

/// Sends one MIDI channel message to a unit at the clock's frame `at` (0: at once).
pub(super) fn send_midi(unit: &Unit, sender: usize, at: u64, status: u8, data_one: u8, data_two: u8) {
    let channel = status & 0x0F;
    let action = match status & 0xF0 {
        0x80 => Action::NoteOff {
            channel,
            note: data_one,
        },
        0x90 => Action::NoteOn {
            channel,
            note: data_one,
            velocity: data_two,
        },
        0xB0 => Action::Control {
            channel,
            controller: data_one,
            value: data_two,
        },
        0xE0 => Action::Bend {
            channel,
            value: u16::from(data_two & 0x7F) << 7 | u16::from(data_one & 0x7F),
        },
        _ => return,
    };
    unit.send(sender, at, action);
}

fn send_now(target: Id, status: u8, data_one: u8, data_two: u8) {
    send_midi(&unit_for(target), 0, 0, status, data_one, data_two);
    crate::apple::audio::sound::start();
}

/// Presses a key on the unit of `target`.
pub(crate) fn trigger_note_on(target: Id, note: u8, velocity: u8, channel: u8) {
    send_now(target, 0x90 | channel & 0x0F, note, velocity);
}

pub(crate) fn trigger_note_off(target: Id, note: u8, channel: u8) {
    send_now(target, 0x80 | channel & 0x0F, note, 0);
}

pub(crate) fn trigger_control_change(target: Id, controller: u8, value: u8, channel: u8) {
    send_now(target, 0xB0 | channel & 0x0F, controller, value);
}

pub(crate) fn trigger_pitch_bend(target: Id, value: u16, channel: u8) {
    send_now(
        target,
        0xE0 | channel & 0x0F,
        (value & 0x7F) as u8,
        (value >> 7 & 0x7F) as u8,
    );
}

/// A sampler holds one instrument, which a program change leaves in place.
pub(crate) fn trigger_program_change(_target: Id, _program: u8, _channel: u8) {}

/// Mixes the units that no engine's graph renders, on the sound thread.
pub(super) fn mix_free_units(output: &mut [f32], rate: f64) {
    let Ok(table) = UNITS.try_lock() else {
        return;
    };
    for unit in table.iter().flat_map(HashMap::values) {
        if !unit.in_graph.load(Ordering::Acquire) {
            unit.render(output, rate, Settings::default());
        }
    }
}

/// Registers the note and loading methods of `AVAudioUnitMIDIInstrument` and `AVAudioUnitSampler`.
pub(super) fn register() {
    let midi_instrument = runtime::class_named("AVAudioUnitMIDIInstrument");
    if midi_instrument != 0 {
        methods(
            midi_instrument,
            &[
                ("initWithAudioComponentDescription:", midi_instrument_init as usize),
                ("startNote:withVelocity:onChannel:", sampler_start_note as usize),
                ("stopNote:onChannel:", sampler_stop_note as usize),
                ("sendController:withValue:onChannel:", sampler_send_controller as usize),
                ("sendPitchBend:onChannel:", sampler_send_pitch_bend as usize),
                ("sendPressure:onChannel:", sampler_send_pressure as usize),
                (
                    "sendPressureForKey:withValue:onChannel:",
                    sampler_send_poly_pressure as usize,
                ),
                ("sendProgramChange:onChannel:", sampler_send_program as usize),
                (
                    "sendProgramChange:bankMSB:bankLSB:onChannel:",
                    sampler_send_program_bank as usize,
                ),
                ("sendMIDIEvent:data1:", sampler_send_midi_two as usize),
                ("sendMIDIEvent:data1:data2:", sampler_send_midi_three as usize),
                ("sendMIDIEventList:", sampler_send_midi_event_list as usize),
                ("sendMIDISysExEvent:", sampler_send_sysex as usize),
            ],
        );
    }

    let sampler = runtime::class_named("AVAudioUnitSampler");
    if sampler != 0 {
        methods(
            sampler,
            &[
                ("loadAudioFilesAtURLs:error:", sampler_load_audio_files as usize),
                (
                    "loadSoundBankInstrumentAtURL:program:bankMSB:bankLSB:error:",
                    sampler_load_sound_bank as usize,
                ),
                ("loadInstrumentAtURL:error:", sampler_load_instrument as usize),
            ],
        );
    }
}

extern "C" fn midi_instrument_init(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn sampler_start_note(this: Id, _: Sel, note: u8, velocity: u8, channel: u8) {
    trigger_note_on(this, note, velocity, channel);
}

extern "C" fn sampler_stop_note(this: Id, _: Sel, note: u8, channel: u8) {
    trigger_note_off(this, note, channel);
}

extern "C" fn sampler_send_controller(this: Id, _: Sel, controller: u8, value: u8, channel: u8) {
    trigger_control_change(this, controller, value, channel);
}

extern "C" fn sampler_send_pitch_bend(this: Id, _: Sel, value: u16, channel: u8) {
    trigger_pitch_bend(this, value, channel);
}

extern "C" fn sampler_send_pressure(_: Id, _: Sel, _pressure: u8, _channel: u8) {}

extern "C" fn sampler_send_poly_pressure(_: Id, _: Sel, _key: u8, _value: u8, _channel: u8) {}

extern "C" fn sampler_send_program(this: Id, _: Sel, program: u8, channel: u8) {
    trigger_program_change(this, program, channel);
}

extern "C" fn sampler_send_program_bank(this: Id, _: Sel, program: u8, _bank_msb: u8, _bank_lsb: u8, channel: u8) {
    trigger_program_change(this, program, channel);
}

extern "C" fn sampler_send_midi_two(this: Id, _: Sel, status: u8, data_one: u8) {
    send_now(this, status, data_one, 0);
}

extern "C" fn sampler_send_midi_three(this: Id, _: Sel, status: u8, data_one: u8, data_two: u8) {
    send_now(this, status, data_one, data_two);
}

extern "C" fn sampler_send_midi_event_list(this: Id, _: Sel, event_list: *const u8) {
    // SAFETY: the caller passes a `MIDIEventList`, whose packets the reader bounds.
    for (status, data_one, data_two) in unsafe { crate::apple::audio::core_midi::channel_messages(event_list) } {
        send_now(this, status, data_one, data_two);
    }
}

/// System exclusive data has no meaning to a sampler.
extern "C" fn sampler_send_sysex(_: Id, _: Sel, _data: Id) {}

/// Sends a loaded instrument to the unit, or says why there is none.
fn finish_load(this: Id, loaded: Result<Bank, (isize, String)>, error_out: *mut Id) -> bool {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    match loaded {
        Ok(bank) => {
            unit_for(this).send(0, 0, Action::Load(Arc::new(bank)));
            true
        }
        Err((code, reason)) => {
            if !error_out.is_null() {
                let failure = extras::error(ERROR_DOMAIN, code, &reason);
                unsafe { *error_out = counted::autorelease(failure) };
            }
            false
        }
    }
}

fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        url => string::get(runtime::send(url, "path", &[])),
    }
}

fn audio_files(paths: &[String]) -> Result<Bank, (isize, String)> {
    if let Some(missing) = paths.iter().find(|path| !std::path::Path::new(path).is_file()) {
        return Err((FILE_NOT_FOUND, format!("There is no file at {missing}.")));
    }
    bank::from_audio_files(paths).map_err(|reason| (INVALID_FILE, reason))
}

/// One preset of an `.sf2` or `.dls` bank, told apart by the file's own header.
pub(super) fn sound_bank(path: &str, program: u8, bank_msb: u8, bank_lsb: u8) -> Result<Bank, (isize, String)> {
    let file = std::fs::read(path).map_err(|_| (FILE_NOT_FOUND, format!("There is no file at {path}.")))?;
    preset_of(&file, program, bank_msb, bank_lsb).ok_or_else(|| {
        let reason = format!("The sound bank {path} has no readable instrument for program {program}.");
        (INVALID_FILE, reason)
    })
}

/// As `sound_bank`, from the bytes of a bank that was read already.
pub(super) fn preset_of(file: &[u8], program: u8, bank_msb: u8, bank_lsb: u8) -> Option<Bank> {
    let drums = bank_msb == PERCUSSION_BANK;
    match file.get(8..12) {
        Some(b"DLS ") => dls::load(file, drums, bank_lsb, program),
        _ => soundfont::load(file, drums, bank_lsb, program),
    }
}

extern "C" fn sampler_load_audio_files(this: Id, _: Sel, urls: Id, error_out: *mut Id) -> bool {
    let paths: Vec<String> = collections::array_items(urls).into_iter().map(path_of).collect();
    finish_load(this, audio_files(&paths), error_out)
}

extern "C" fn sampler_load_sound_bank(
    this: Id,
    _: Sel,
    url: Id,
    program: u8,
    bank_msb: u8,
    bank_lsb: u8,
    error_out: *mut Id,
) -> bool {
    finish_load(this, sound_bank(&path_of(url), program, bank_msb, bank_lsb), error_out)
}

extern "C" fn sampler_load_instrument(this: Id, _: Sel, url: Id, error_out: *mut Id) -> bool {
    let path = path_of(url);
    let extension = std::path::Path::new(&path)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    let loaded = match extension.as_deref() {
        Some("sf2" | "dls") => sound_bank(&path, 0, 0x79, 0),
        // Apple's own preset files have no public description.
        Some("aupreset" | "exs") => Err((INVALID_FILE, format!("Instrument files like {path} are not read."))),
        _ => audio_files(&[path]),
    };
    finish_load(this, loaded, error_out)
}
