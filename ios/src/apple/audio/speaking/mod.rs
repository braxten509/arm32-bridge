//! Apple's text to speech, spoken by the phone's own voices and played in our own sound output.
//!
//! Used by `crate::apple::register`. Uses the phone service "voice" (`IosVoice.kt`) through
//! `services::phone_services`, the run loop for the delegate calls and `audio::sound`, which mixes
//! the speech with the game's other sound.
//!
//! Where there is no phone or no voice, a text ends as soon as it starts, so that a waiting game goes on.
//!
//! Main parts, in order: the parts, `register`, what every part asks about the phone, and text helpers.

mod playing;
mod synthesizer;
mod utterances;
mod voices;
mod writing;

pub(super) use playing::mix;

use crate::apple::services::phone_services::{self, News};
use std::sync::Once;

/// The phone service that speaks.
const SERVICE: &str = "voice";

/// Registers `AVSpeechUtterance`, `AVSpeechSynthesisVoice` and `AVSpeechSynthesizer`.
pub fn register() {
    utterances::register();
    voices::register();
    synthesizer::register();
}

/// Whether there is a phone that can speak.
fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

/// Gives the phone a command, hearing its news from the first one on.
fn tell(command: &str, words: &[&str]) {
    static HEARING: Once = Once::new();
    HEARING.call_once(|| phone_services::listen(SERVICE, heard));
    phone_services::ask(SERVICE, command, words);
}

/// What the phone tells about one text, on any thread: its sound, its words, and its end.
fn heard(news: &News) {
    let word = |place: usize| news.words.get(place).map_or("", String::as_str);
    let number = |place: usize| word(place).parse::<u64>().unwrap_or(0);
    let job = number(0);
    match news.event.as_str() {
        "sound" => {
            let rate = number(1) as f64;
            let samples = mono(&news.bytes, number(2), number(3) as usize);
            // Another rate would make no sound or no end of it.
            if (1_000.0..=768_000.0).contains(&rate) && !samples.is_empty() && !writing::sound(job, rate, &samples) {
                playing::sound(job, rate, &samples);
            }
        }
        "word" => {
            let (frame, start, end) = (number(1), number(2) as usize, number(3) as usize);
            if !writing::word(job, frame, start, end) {
                playing::word(job, frame, start, end);
            }
        }
        "done" | "failed" => {
            if !writing::done(job) {
                playing::done(job);
            }
        }
        _ => {}
    }
}

/// One channel of floats from what Android's synthesizer makes: 16 bits (2), 8 bits (3) or floats (4).
fn mono(bytes: &[u8], encoding: u64, channels: usize) -> Vec<f32> {
    const BITS_16: u64 = 2;
    const BITS_8: u64 = 3;
    const FLOATS: u64 = 4;
    let channels = channels.max(1);
    let values: Vec<f32> = match encoding {
        BITS_16 => bytes
            .chunks_exact(2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect(),
        BITS_8 => bytes.iter().map(|&byte| (f32::from(byte) - 128.0) / 128.0).collect(),
        FLOATS => bytes
            .chunks_exact(4)
            .map(|four| f32::from_le_bytes([four[0], four[1], four[2], four[3]]))
            .collect(),
        _ => Vec::new(),
    };
    values
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}
