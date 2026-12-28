//! `AVMIDIPlayer`: plays a Standard MIDI File with a sound bank's instruments, or with the built-in synth.
//!
//! Used by `super::register`, by `super::playback`, which calls `mix` for the sound and `deliver` for the
//! completion blocks. Uses `super::{midi_file, sampler, synth}` to read the file and to play its notes.
//!
//! As on an iPhone a sound bank that is missing or cannot be read is no error: the built-in synth plays.
//! Each of the sixteen channels has a unit of its own, so that each can hold its own instrument. The
//! events are placed by the sound thread as it gets to them.
//!
//! Main parts, in order: a song and a player, `register`, reading a file and a bank, the sound thread's
//! turn, the completion blocks, and the Objective-C methods.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::bank::Bank;
use super::midi_file::parse_midi_bytes;
use super::music_events::EventPayload;
use super::synth::{self, Action, Settings, Unit};
use super::{playback, sampler};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const INSTANCE_SIZE: usize = 8;
const CHANNELS: usize = 16;
/// The channel that plays drums, the tenth.
const DRUM_CHANNEL: usize = 9;
/// Bank numbers of a sound bank's melodic instruments and drum kits.
const MELODIC_BANK: u8 = 0x79;
const DRUM_BANK: u8 = 0x78;
const ERROR_DOMAIN: &str = "com.apple.coreaudio.avfaudio";
/// The errors an iPhone gives for a file that cannot be opened and for data that is no song.
const NO_FILE: isize = -1;
const NO_DATA: isize = -10871;
/// Beats a minute before the song names its own.
const USUAL_TEMPO: f64 = 120.0;
/// The largest sound bank that is read.
const MOST_BANK_BYTES: u64 = 256 * 1024 * 1024;

/// One channel message and the second it is due.
#[derive(Clone, Copy)]
struct Message {
    at: f64,
    status: u8,
    first: u8,
    second: u8,
}

/// The instruments the song asks for, by program and whether drums; empty without a sound bank.
type Instruments = HashMap<(u8, bool), Arc<Bank>>;

struct Player {
    messages: Vec<Message>,
    duration: f64,
    instruments: Instruments,
    units: Vec<Arc<Unit>>,
    position: f64,
    /// The first message still to be played.
    next: usize,
    playing: bool,
    rate: f32,
    /// The game's block for the end, copied, or 0.
    completion: usize,
}

static PLAYERS: Mutex<Option<HashMap<Id, Player>>> = Mutex::new(None);
/// Completion blocks whose time has come.
static DUE: Mutex<Vec<usize>> = Mutex::new(Vec::new());

fn players() -> MutexGuard<'static, Option<HashMap<Id, Player>>> {
    PLAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn due() -> MutexGuard<'static, Vec<usize>> {
    DUE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let class = define_class("AVMIDIPlayer", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithContentsOfURL:soundBankURL:error:", init_with_url as usize),
            ("initWithData:soundBankURL:error:", init_with_data as usize),
            ("prepareToPlay", prepare as usize),
            ("play:", play as usize),
            ("stop", stop as usize),
            ("isPlaying", is_playing as usize),
            ("duration", duration as usize),
            ("currentPosition", position as usize),
            ("setCurrentPosition:", set_position as usize),
            ("rate", rate as usize),
            ("setRate:", set_rate as usize),
        ],
    );
    sweeper::sweep_releasing_class(class, |gone| {
        let removed = players().as_mut().and_then(|players| players.remove(&gone));
        if let Some(player) = removed.filter(|player| player.completion != 0) {
            block_release(player.completion as *mut BlockHeader);
        }
    });
}

/// A song's changes of speed with the second each falls on, in order of beats.
struct Tempos {
    /// Beat, second and beats a minute from there on.
    points: Vec<(f64, f64, f64)>,
}

impl Tempos {
    fn new(mut changes: Vec<(f64, f64)>) -> Tempos {
        changes.sort_by(|first, second| first.0.total_cmp(&second.0));
        let mut points = vec![(0.0, 0.0, USUAL_TEMPO)];
        for (beat, tempo) in changes {
            let (from, second, before) = points[points.len() - 1];
            let beat = beat.max(from);
            points.push((beat, second + (beat - from) * 60.0 / before, tempo));
        }
        Tempos { points }
    }

    /// The second that `beat` falls on.
    fn seconds(&self, beat: f64) -> f64 {
        if beat <= 0.0 {
            return 0.0;
        }
        let at = self.points.partition_point(|point| point.0 < beat);
        let (from, second, tempo) = self.points[at.saturating_sub(1)];
        second + (beat - from) * 60.0 / tempo
    }
}

/// The file's channel messages in order of time, and how long it lasts in seconds.
fn messages_of(bytes: &[u8]) -> Result<(Vec<Message>, f64), i32> {
    let file = parse_midi_bytes(bytes, 0)?;
    // The player takes no part of a song that ends early.
    if let Some(code) = file.error {
        return Err(code);
    }
    let changes = file
        .tempo_events
        .iter()
        .filter_map(|(beat, payload)| match payload {
            EventPayload::Tempo { tempo } if *tempo > 0.0 => Some((*beat, *tempo)),
            _ => None,
        })
        .collect();
    let tempos = Tempos::new(changes);
    let seconds = |beat: f64| tempos.seconds(beat);
    let low = |value: u32| (value & 0x7F) as u8;
    let mut messages = Vec::new();
    let mut end: f64 = 0.0;
    for (beat, payload) in file.tracks.iter().flatten() {
        let at = seconds(*beat);
        end = end.max(at);
        let mut add = |at: f64, kind: u8, channel: u32, first: u8, second: u8| {
            let status = kind | (channel & 0x0F) as u8;
            messages.push(Message {
                at,
                status,
                first,
                second,
            });
        };
        match *payload {
            EventPayload::MidiNote {
                channel,
                key,
                velocity,
                duration,
            } => {
                let release = seconds(*beat + duration.max(0.0));
                add(at, 0x90, channel, low(key), low(velocity));
                add(release, 0x80, channel, low(key), 0);
                end = end.max(release);
            }
            EventPayload::ControlChange {
                channel,
                message_type,
                value,
            } => add(at, 0xB0, channel, low(message_type as u32), low(value)),
            EventPayload::ProgramChange {
                channel,
                program_number,
            } => add(at, 0xC0, channel, low(program_number), 0),
            EventPayload::PitchBend { channel, value } => add(at, 0xE0, channel, low(value), low(value >> 7)),
            _ => {}
        }
    }
    // At one time, notes end before programs change and new notes start.
    messages.sort_by(|first, second| {
        let order = |message: &Message| match message.status & 0xF0 {
            0x80 => 0,
            0x90 => 2,
            _ => 1,
        };
        first.at.total_cmp(&second.at).then(order(first).cmp(&order(second)))
    });
    Ok((messages, end))
}

/// A sound bank's bytes; `None` for one that is missing or too large.
fn bank_bytes(path: &str) -> Option<Vec<u8>> {
    let facts = std::fs::metadata(path).ok()?;
    if !facts.is_file() || facts.len() > MOST_BANK_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// The instruments of a bank that the messages ask for; none where the bank cannot be read.
fn instruments_of(path: &str, messages: &[Message]) -> Instruments {
    let mut wanted: Vec<(u8, bool)> = vec![(0, false)];
    for message in messages {
        let channel = usize::from(message.status & 0x0F);
        match message.status & 0xF0 {
            0xC0 => wanted.push((message.first, channel == DRUM_CHANNEL)),
            0x90 if channel == DRUM_CHANNEL => wanted.push((0, true)),
            _ => {}
        }
    }
    wanted.sort_unstable();
    wanted.dedup();
    let Some(file) = bank_bytes(path) else {
        crate::log!("AVMIDIPlayer: the sound bank cannot be read; the built-in synth plays");
        return Instruments::new();
    };
    wanted
        .into_iter()
        .filter_map(|(program, drums)| {
            let bank = if drums { DRUM_BANK } else { MELODIC_BANK };
            let loaded = sampler::preset_of(&file, program, bank, 0)?;
            Some(((program, drums), Arc::new(loaded)))
        })
        .collect()
}

/// Gives a channel's unit the instrument of `program`, or the bank's first.
fn choose(player: &Player, sender: Id, channel: usize, program: u8, at: u64) {
    let drums = channel == DRUM_CHANNEL;
    let found = player
        .instruments
        .get(&(program, drums))
        .or_else(|| player.instruments.get(&(0, drums)))
        .or_else(|| player.instruments.get(&(0, false)));
    if let Some(bank) = found {
        player.units[channel].send(sender, at, Action::Load(Arc::clone(bank)));
    }
}

fn give(player: &Player, sender: Id, message: Message, at: u64) {
    let channel = usize::from(message.status & 0x0F);
    if message.status & 0xF0 == 0xC0 {
        choose(player, sender, channel, message.first, at);
    } else {
        sampler::send_midi(
            &player.units[channel],
            sender,
            at,
            message.status,
            message.first,
            message.second,
        );
    }
}

/// Puts the player at `seconds`: silent, with the channels set as the song has set them by then.
fn seek(player: &mut Player, sender: Id, seconds: f64) {
    for (channel, unit) in player.units.iter().enumerate() {
        unit.send(sender, 0, Action::Silence);
        choose(player, sender, channel, 0, 0);
    }
    player.position = seconds;
    player.next = player.messages.partition_point(|message| message.at < player.position);
    for index in 0..player.next {
        let message = player.messages[index];
        if !matches!(message.status & 0xF0, 0x80 | 0x90) {
            give(player, sender, message, 0);
        }
    }
}

/// Plays what falls in this turn of the sound thread, `frames` frames at `rate`.
pub(super) fn mix(output: &mut [f32], frames: usize, rate: f64) {
    let Ok(mut table) = PLAYERS.try_lock() else {
        return;
    };
    for (&sender, player) in table.iter_mut().flatten() {
        if player.playing {
            let speed = f64::from(player.rate).max(0.0);
            let until = player.position + frames as f64 / rate * speed;
            while let Some(&message) = player.messages.get(player.next) {
                // The last messages stand at the very end.
                if message.at > until || (message.at >= until && until < player.duration) {
                    break;
                }
                let after = ((message.at - player.position) / speed.max(f64::EPSILON) * rate).max(0.0);
                give(player, sender, message, synth::clock() + after as u64);
                player.next += 1;
            }
            // A place set beyond the end stays where it was set.
            player.position = until.min(player.duration).max(player.position);
            if until >= player.duration {
                player.playing = false;
                if player.completion != 0 {
                    due().push(std::mem::take(&mut player.completion));
                }
            }
        }
        for unit in &player.units {
            unit.render(output, rate, Settings::default());
        }
    }
}

/// Calls the completion blocks that are due, on the sequencer thread and with no lock held.
pub(super) fn deliver() {
    let blocks = std::mem::take(&mut *due());
    for block in blocks {
        let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
        let invoke: extern "C" fn(usize) = unsafe { std::mem::transmute(invoke) };
        invoke(block);
        block_release(block as *mut BlockHeader);
    }
}

fn fail(this: Id, error_out: *mut Id, code: isize) -> Id {
    if !error_out.is_null() {
        let text = format!("The operation couldn’t be completed. ({ERROR_DOMAIN} error {code}.)");
        let failure = extras::error(ERROR_DOMAIN, code, &text);
        unsafe { *error_out = counted::autorelease(failure) };
    }
    counted::release(this);
    0
}

fn path_of(url: Id) -> String {
    match url {
        0 => String::new(),
        url => string::get(runtime::send(url, "path", &[])),
    }
}

fn load(this: Id, bytes: &[u8], bank: Id, error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        unsafe { *error_out = 0 };
    }
    let (messages, duration) = match messages_of(bytes) {
        Ok(found) => found,
        Err(code) => return fail(this, error_out, code as isize),
    };
    let instruments = match bank {
        0 => Instruments::new(),
        bank => instruments_of(&path_of(bank), &messages),
    };
    let mut player = Player {
        messages,
        duration,
        instruments,
        units: (0..CHANNELS).map(|_| Unit::new()).collect(),
        position: 0.0,
        next: 0,
        playing: false,
        rate: 1.0,
        completion: 0,
    };
    seek(&mut player, this, 0.0);
    players().get_or_insert_with(HashMap::new).insert(this, player);
    this
}

extern "C" fn init_with_url(this: Id, _: Sel, url: Id, bank: Id, error_out: *mut Id) -> Id {
    match std::fs::read(path_of(url)) {
        Ok(bytes) => load(this, &bytes, bank, error_out),
        Err(_) => fail(this, error_out, NO_FILE),
    }
}

extern "C" fn init_with_data(this: Id, _: Sel, bytes: Id, bank: Id, error_out: *mut Id) -> Id {
    if bytes == 0 {
        return fail(this, error_out, NO_DATA);
    }
    load(this, &data::bytes(bytes), bank, error_out)
}

/// Does `work` on a player that was made well.
fn with<Output>(this: Id, work: impl FnOnce(&mut Player) -> Output) -> Option<Output> {
    players().as_mut().and_then(|players| players.get_mut(&this)).map(work)
}

extern "C" fn prepare(_: Id, _: Sel) {
    crate::apple::audio::sound::start();
}

extern "C" fn play(this: Id, _: Sel, completion: usize) {
    let block = match completion {
        0 => 0,
        completion => block_copy(completion as *mut BlockHeader) as usize,
    };
    let replaced = with(this, |player| {
        let replaced = std::mem::replace(&mut player.completion, block);
        // At its end too it plays, and the sound thread's next turn ends it.
        player.playing = true;
        replaced
    });
    match replaced {
        Some(0) => {}
        Some(old) => block_release(old as *mut BlockHeader),
        None if block != 0 => block_release(block as *mut BlockHeader),
        None => {}
    }
    crate::apple::audio::sound::start();
    playback::wake();
}

extern "C" fn stop(this: Id, _: Sel) {
    with(this, |player| {
        if !player.playing {
            return;
        }
        player.playing = false;
        player.units.iter().for_each(|unit| unit.send(this, 0, Action::Silence));
        // The end of playing, however it comes, is told.
        if player.completion != 0 {
            due().push(std::mem::take(&mut player.completion));
        }
    });
    playback::wake();
}

extern "C" fn is_playing(this: Id, _: Sel) -> bool {
    with(this, |player| player.playing).unwrap_or(false)
}

extern "C" fn duration(this: Id, _: Sel) -> f64 {
    with(this, |player| player.duration).unwrap_or(0.0)
}

extern "C" fn position(this: Id, _: Sel) -> f64 {
    with(this, |player| player.position).unwrap_or(0.0)
}

/// An iPhone refuses a value it cannot use, and keeps the one it had.
fn refuse() {
    collections::raise_named(ERROR_DOMAIN, "error -50".to_string());
}

extern "C" fn set_position(this: Id, _: Sel, seconds: f64) {
    if !seconds.is_finite() || seconds < 0.0 {
        return refuse();
    }
    with(this, |player| seek(player, this, seconds));
}

extern "C" fn rate(this: Id, _: Sel) -> f32 {
    with(this, |player| player.rate).unwrap_or(1.0)
}

extern "C" fn set_rate(this: Id, _: Sel, rate: f32) {
    if !rate.is_finite() || rate <= 0.0 {
        return refuse();
    }
    with(this, |player| player.rate = rate);
}
