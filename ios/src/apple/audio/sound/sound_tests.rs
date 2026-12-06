//! Unit tests for `AUGraph` mixing, `AVAudioPlayer` playback/lifecycle, and system sounds.
//!
//! Used by `cargo test` via `sound::sound_tests`. Exercises graph render callbacks, panning,
//! resampling, self-disposing callbacks, CAF/WAV music playback and seeking, reference-counted
//! player stop-on-release, and one-at-a-time system sounds.
//!
//! Main parts, in order: test statics, unit tests covering the mixer, `AVAudioPlayer`, and
//! system sounds, and private tone/WAV/CAF fixture helpers.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::super::{audio_file, audio_queue};
use super::graph::{
    graph_add_node, graph_dispose, graph_node_info, graph_set_node_input_callback, graph_start, new_graph, with_graph,
    DEFAULT_MAX_FRAMES, INPUT_SCOPE, MAXIMUM_FRAMES_PER_SLICE, STREAM_FORMAT,
};
use super::graph_render::mix_graph;
use super::music_decode::{decode_packet, open, Opened, Source};
use super::music_player::Player;
use super::system_sounds::{play_system_source, retire, SOUNDING};
use super::unit_controls::{unit_set_parameter, unit_set_property};
use super::wav_header;
use crate::apple::core_data::data;
use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::run;

/// Maximum frames requested from the test `tone` callback in a single render call.
static TONE_MOST_FRAMES: AtomicU32 = AtomicU32::new(0);
static DISPOSING_GRAPH: AtomicUsize = AtomicUsize::new(0);
static DISPOSING_CALLS: AtomicU32 = AtomicU32::new(0);

#[test]
fn mixer_plays_game_callback_panned_and_resampled() {
    let description = [
        u32::from_be_bytes(*b"aumx"),
        u32::from_be_bytes(*b"3dem"),
        u32::from_be_bytes(*b"appl"),
        0,
        0,
    ];
    let mut node = 0;
    assert_eq!(graph_add_node(0, description.as_ptr(), &mut node), 0);
    let mut unit = 0;
    graph_node_info(0, node, std::ptr::null_mut(), &mut unit);
    let callback = [tone as usize, 0];
    graph_set_node_input_callback(0, node, 3, callback.as_ptr());
    let mut format = [0u8; 40];
    format[..8].copy_from_slice(&22050f64.to_ne_bytes());
    for (i, field) in [u32::from_be_bytes(*b"lpcm"), 0xC, 2, 1, 2, 1, 16, 0]
        .iter()
        .enumerate()
    {
        format[8 + i * 4..12 + i * 4].copy_from_slice(&field.to_ne_bytes());
    }
    unit_set_property(unit, STREAM_FORMAT, INPUT_SCOPE, 3, format.as_ptr(), 40);
    unit_set_parameter(unit, 5, INPUT_SCOPE, 3, 1.0, 0);
    unit_set_parameter(unit, 3, INPUT_SCOPE, 3, 0.0, 0);
    with_graph(|state| state.running.insert(0, true));
    let mut out = vec![0f32; 4410 * 2];
    // This graph's mixer only: the full mix also pulls in other
    // subsystems' audio, which other tests run in parallel.
    let render = |out: &mut [f32]| {
        out.fill(0.0);
        mix_graph(out, 4410, 44100.0);
    };
    render(&mut out);
    let (left, right) = (energy(&out, 0), energy(&out, 1));
    assert!(
        left > 100.0 && (left - right).abs() < left * 0.01,
        "centred tone: {left} {right}"
    );
    // 0.1 s needs about 2200 source frames, but one call never asks for more than iOS's maximum.
    let most = TONE_MOST_FRAMES.load(Ordering::Relaxed);
    assert!(most > 0 && most <= DEFAULT_MAX_FRAMES, "{most} frames in one call");
    // Hard right: the left side goes quiet.
    unit_set_parameter(unit, 0, INPUT_SCOPE, 3, 90.0, 0);
    render(&mut out);
    let (left, right) = (energy(&out, 0), energy(&out, 1));
    assert!(left < right * 0.01, "hard right: {left} {right}");
    // 22050 Hz played at 44100: the tone keeps its pitch (441 Hz = 100 output frames a cycle).
    let crossings = out
        .chunks_exact(2)
        .map(|frame| frame[1])
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|window| window[0] < 0.0 && window[1] >= 0.0)
        .count();
    assert!((43..=45).contains(&crossings), "{crossings} cycles in 0.1 s");
    // Disabled: silence.
    unit_set_parameter(unit, 5, INPUT_SCOPE, 3, 0.0, 0);
    render(&mut out);
    assert_eq!(energy(&out, 1), 0.0);
    // A callback that disposes of its own graph is not called again.
    let mut graph = 0;
    new_graph(&mut graph);
    DISPOSING_GRAPH.store(graph, Ordering::Relaxed);
    let mut node = 0;
    assert_eq!(graph_add_node(graph, description.as_ptr(), &mut node), 0);
    let callback = [dispose_own_graph as usize, 0];
    graph_set_node_input_callback(graph, node, 0, callback.as_ptr());
    // Small slices, so one turn asks it several times.
    let (mut own, slice) = (0, 16u32);
    graph_node_info(graph, node, std::ptr::null_mut(), &mut own);
    unit_set_property(
        own,
        MAXIMUM_FRAMES_PER_SLICE,
        0,
        0,
        &slice as *const u32 as *const u8,
        4,
    );
    graph_start(graph);
    render(&mut out);
    assert_eq!(
        DISPOSING_CALLS.load(Ordering::Relaxed),
        1,
        "called after its graph was disposed"
    );
}

/// Verifies `AVAudioPlayer` reports `-data` when created from data and `-url` when from a file.
#[test]
fn player_keeps_data_or_url_it_was_made_from() {
    run::setup();
    let make = |selector: &str, from: Id| {
        let player = runtime::send(runtime::class_named("AVAudioPlayer"), "alloc", &[]);
        runtime::send(player, selector, &[from, 0])
    };
    let audio_data = data::make(&wav(22050, 0.1));
    let from_data = make("initWithData:error:", audio_data);
    assert_ne!(from_data, 0);
    assert_eq!(runtime::send(from_data, "data", &[]), audio_data);
    assert_eq!(runtime::send(from_data, "url", &[]), 0);
    let path = std::env::temp_dir().join(format!("gamebridge-player-{}.wav", std::process::id()));
    std::fs::write(&path, wav(22050, 0.1)).unwrap();
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&path.to_string_lossy())],
    );
    let from_file = make("initWithContentsOfURL:error:", url);
    std::fs::remove_file(&path).unwrap();
    assert_eq!(runtime::send(from_file, "url", &[]), url);
    assert_eq!(runtime::send(from_file, "data", &[]), 0);
}

/// Verifies releasing the last reference to an `AVAudioPlayer` stops it while retained ones play.
#[test]
fn released_player_stops_playing() {
    run::setup();
    let make = || {
        let player = runtime::send(runtime::class_named("AVAudioPlayer"), "alloc", &[]);
        runtime::send(player, "initWithData:error:", &[data::make(&wav(22050, 0.5)), 0])
    };
    let (released, held) = (make(), make());
    runtime::send(released, "setNumberOfLoops:", &[usize::MAX]);
    runtime::send(released, "play", &[]);
    runtime::send(held, "retain", &[]);
    runtime::send(held, "play", &[]);
    assert_eq!(runtime::send(released, "isPlaying", &[]) & 0xFF, 1);
    runtime::send(released, "release", &[]);
    runtime::send(held, "release", &[]);
    assert_eq!(runtime::send(released, "isPlaying", &[]) & 0xFF, 0, "released: stopped");
    assert_eq!(runtime::send(held, "isPlaying", &[]) & 0xFF, 1, "still held: plays on");
    runtime::send(held, "stop", &[]);
}

/// Verifies `AVAudioPlayer` plays, reports duration, and seeks inside CAF files via `audio_file`.
#[test]
fn music_in_caf_file_plays_and_seeks() {
    let source = Source::Bytes(Arc::new(caf(22050, 1.0)));
    let (_, rate) = open(&source).expect("a CAF file opens");
    assert_eq!(rate, 22050.0);
    let player = Player::new(source, rate);
    assert!((player.duration() - 1.0).abs() < 0.01, "{}", player.duration());
    player.ensure_worker();
    player.playing.store(true, Ordering::Relaxed);
    assert!(!play_for(&player, 0.5));
    let time = player.current_time();
    assert!((time - 0.5).abs() < 0.03, "half way: {time}");
    let mut out = vec![0f32; 64 * 2];
    // As play_for: decoded sound first, and a turn the decoder held the
    // queue through (try_lock missed) mixes nothing, so it goes again.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !out.iter().any(|&sample| sample.abs() > 0.1) && Instant::now() < deadline {
        wait_for_decoded(&player);
        out.fill(0.0);
        player.mix_into(&mut out, 64, 22050.0);
    }
    assert!(out.iter().any(|&sample| sample.abs() > 0.1), "the tone is heard");
    player.seek(0.6);
    assert!(!play_for(&player, 0.2));
    let time = player.current_time();
    assert!((time - 0.8).abs() < 0.03, "after a seek to 0.6 and 0.2 s: {time}");
    assert!(play_for(&player, 0.5), "then it ends");
    player.queue().quit = true;
    player.wake.notify_all();
}

/// Verifies a truncated packet does not terminate decoding before subsequent packets run out.
#[test]
fn packet_running_past_data_is_not_end_of_sound() {
    let format = audio_file::pcm(22050.0, 1, 16, false, false);
    let file = audio_file::Parsed {
        format,
        data: vec![0u8; 4],
        packets: vec![
            audio_file::Packet {
                offset: 0,
                size: 8,
                frames: 4,
            },
            audio_file::Packet {
                offset: 4,
                size: 2,
                frames: 1,
            },
        ],
        ..Default::default()
    };
    let decoder = audio_queue::Decoder::new(&format, &[]).expect("PCM decodes");
    let mut opened = Opened::Packets {
        file,
        decoder,
        next: 0,
        skip: 0,
    };
    assert!(
        decode_packet(&mut opened).is_some(),
        "the short first packet is still decoded"
    );
    assert!(decode_packet(&mut opened).is_some(), "the packet after it is decoded");
    assert!(
        decode_packet(&mut opened).is_none(),
        "the end comes when no packet is left"
    );
}

#[test]
fn music_player_keeps_time_loops_and_seeks() {
    let player = Player::new(Source::Bytes(Arc::new(wav(22050, 1.0))), 22050.0);
    player.queue().loops = 1;
    player.queue().loops_left = 1;
    player.ensure_worker();
    player.playing.store(true, Ordering::Relaxed);
    assert!(!play_for(&player, 0.5));
    let time = player.current_time();
    assert!((time - 0.5).abs() < 0.03, "half way: {time}");
    assert_eq!(player.queue().loops, 1, "the loop setting doesn't change while playing");
    // Into the second pass: time starts again from zero.
    assert!(!play_for(&player, 0.75));
    let time = player.current_time();
    assert!((time - 0.25).abs() < 0.03, "second pass: {time}");
    // Then the end: stopped and back at the start.
    assert!(play_for(&player, 1.0));
    assert!(!player.playing.load(Ordering::Relaxed));
    // Seeking reports the place the sound plays from.
    player.seek(0.6);
    player.playing.store(true, Ordering::Relaxed);
    assert!(!play_for(&player, 0.2));
    let time = player.current_time();
    assert!((time - 0.8).abs() < 0.03, "after a seek to 0.6 and 0.2 s: {time}");
    assert!((player.duration() - 1.0).abs() < 0.01);
    player.queue().quit = true;
    player.wake.notify_all();
}

/// Verifies playing a second system sound stops the first and ends its worker thread.
#[test]
fn new_system_sound_stops_playing_sound() {
    let first = play_system_source(Source::Bytes(Arc::new(wav(22050, 1.0)))).unwrap();
    let second = play_system_source(Source::Bytes(Arc::new(wav(22050, 1.0)))).unwrap();
    assert!(!first.playing.load(Ordering::Relaxed), "the first sound stopped");
    assert!(second.playing.load(Ordering::Relaxed));
    assert!(
        SOUNDING
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(_, player)| Arc::ptr_eq(player, &second)),
        "only the new one is playing"
    );
    // The worker holds its own reference until it ends.
    for _ in 0..250 {
        if Arc::strong_count(&first) == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(Arc::strong_count(&first), 1, "the first sound's worker ended");
    retire(&second);
    *SOUNDING.lock().unwrap() = None;
}

#[test]
fn mp3_music_decodes() {
    let Some(path) = std::env::var_os("IOS_TEST_MP3") else {
        return;
    };
    let (
        Opened::Read {
            mut reader,
            mut decoder,
            ..
        },
        rate,
    ) = open(&Source::File(path.to_string_lossy().into_owned())).unwrap()
    else {
        panic!("an MP3 file is read by Symphonia")
    };
    assert!(rate > 8000.0);
    let packet = reader.next_packet().unwrap();
    assert!(decoder.decode(&packet).is_ok());
}

/// Game-style render callback generating a 16-bit mono 441 Hz tone.
extern "C" fn tone(_data: usize, _flags: *mut u32, stamp: *const u8, _bus: u32, frames: u32, list: *mut u8) -> i32 {
    TONE_MOST_FRAMES.fetch_max(frames, Ordering::Relaxed);
    unsafe {
        let start = *(stamp as *const f64);
        let samples = *(list.add(16) as *const *mut i16);
        for i in 0..frames as usize {
            let seconds = (start + i as f64) / 22050.0;
            *samples.add(i) = ((seconds * 441.0 * std::f64::consts::TAU).sin() * 16000.0) as i16;
        }
    }
    0
}

extern "C" fn dispose_own_graph(
    _data: usize,
    _flags: *mut u32,
    _stamp: *const u8,
    _bus: u32,
    _frames: u32,
    _list: *mut u8,
) -> i32 {
    DISPOSING_CALLS.fetch_add(1, Ordering::Relaxed);
    graph_dispose(DISPOSING_GRAPH.load(Ordering::Relaxed));
    0
}

fn energy(out: &[f32], channel: usize) -> f32 {
    out.iter()
        .skip(channel)
        .step_by(2)
        .map(|sample| sample * sample)
        .sum::<f32>()
}

/// Builds a 16-bit stereo WAV tone in memory of duration `seconds` at `rate`.
fn wav(rate: u32, seconds: f64) -> Vec<u8> {
    let frames = (rate as f64 * seconds) as u32;
    let mut file = wav_header(rate, frames * 4);
    for i in 0..frames {
        let sample = ((i as f64 / rate as f64 * 440.0 * std::f64::consts::TAU).sin() * 8000.0) as i16;
        file.extend_from_slice(&sample.to_le_bytes());
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

/// Mixes `player` for `seconds` at 44100 Hz, waiting on its decoder; returns `true` at track end.
fn play_for(player: &Arc<Player>, seconds: f64) -> bool {
    let mut out = vec![0f32; 512 * 2];
    for _ in 0..(seconds * 44100.0 / 512.0).round() as usize {
        wait_for_decoded(player);
        // A turn finding the decoder holding the queue plays nothing (a
        // real sound card's does too): this test's turns all play.
        for _ in 0..1000 {
            let before = player.queue().played;
            if player.mix_into(&mut out, 512, 44100.0) {
                return true;
            }
            if player.queue().played != before {
                break;
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    }
    false
}

/// Waits up to 10 seconds for the decoder worker to fill the queue or mark track end.
fn wait_for_decoded(player: &Arc<Player>) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let queue = player.queue();
        if queue.ended || queue.seek.is_none() && queue.stream.frames() >= 1200 {
            break;
        }
        drop(queue);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Builds a 16-bit big-endian stereo CAF tone in memory matching `wav`.
fn caf(rate: u32, seconds: f64) -> Vec<u8> {
    let pcm: Vec<u8> = wav(rate, seconds)[44..]
        .chunks_exact(2)
        .flat_map(|pair| [pair[1], pair[0]])
        .collect();
    let mut file = b"caff\0\x01\0\0desc".to_vec();
    file.extend_from_slice(&32u64.to_be_bytes());
    file.extend_from_slice(&(rate as f64).to_be_bytes());
    file.extend_from_slice(b"lpcm");
    // Flags (integer, big-endian), bytes and frames a packet, channels, bits.
    for value in [0u32, 4, 1, 2, 16] {
        file.extend_from_slice(&value.to_be_bytes());
    }
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(pcm.len() as u64 + 4).to_be_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&pcm);
    file
}
