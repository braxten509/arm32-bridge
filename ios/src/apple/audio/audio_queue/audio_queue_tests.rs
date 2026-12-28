//! Unit tests for `AudioQueue` offline decoding, buffer return, properties, and shutdown.
//!
//! Used by `cargo test` via `audio_queue::audio_queue_tests`. Uses `audio_queue` internals and
//! `audio_file` to exercise FMOD-style offline rendering, reset handling, and cross-thread Stop
//! and Dispose synchronization.
//!
//! Main parts, in order: test fixture types and helpers (`wav`, `Feeder`, `refill`, `fill`),
//! followed by the end-to-end offline render and callback-synchronization test.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::super::audio_file::{self, four, Asbd};
use super::offline::{offline_render, set_offline_render_format};
use super::playback::{allocate_buffer, dispose, enqueue_buffer, new_output, reset, start, stop};
use super::properties::{get_property, set_property};
use super::{deliver, queue, CALLBACK_WAIT_HERE, ENQUEUE_DURING_RESET, INVALID_PROPERTY, PARAMETER};
use crate::apple::shared::test_gate::{open_when_blocking, Gate, HANG_LIMIT};

struct Feeder {
    queue: usize,
    data: Vec<u8>,
    at: usize,
    handed_back: usize,
    refused: usize,
}

#[own_test]
fn offline_render_decodes_resamples_and_hands_buffers_back() {
    let parsed = audio_file::parse(&wav(22050, 0.5)).unwrap();
    assert_eq!(
        (parsed.format.rate, parsed.format.channels, parsed.format.bits),
        (22050.0, 1, 16)
    );
    // AudioFile property IDs as Apple has them (DataOffset 'doff', IsOptimized 'optm').
    assert_eq!(
        audio_file::property(&parsed, four(b"doff")),
        Some(44i64.to_ne_bytes().to_vec())
    );
    assert!(
        audio_file::property(&parsed, four(b"optm")).is_some()
            && audio_file::property(&parsed, four(b"dofs")).is_none()
    );
    // A WAV claiming 0-bit samples, or a block too small for its channels, is refused.
    let mut broken = wav(22050, 0.1);
    broken[34..36].copy_from_slice(&0u16.to_le_bytes());
    assert!(audio_file::parse(&broken).is_err());
    let mut ima = wav(22050, 0.1);
    ima[20..22].copy_from_slice(&0x11u16.to_le_bytes());
    ima[32..34].copy_from_slice(&2u16.to_le_bytes());
    assert!(audio_file::parse(&ima).is_err());
    let data = parsed.data.clone();
    let feeder = Box::into_raw(Box::new(Feeder {
        queue: 0,
        data,
        at: 0,
        handed_back: 0,
        refused: 0,
    }));
    let mut queue_handle = 0;
    assert_eq!(
        new_output(
            &parsed.format as *const Asbd as *const u8,
            refill as usize,
            feeder as usize,
            0,
            0,
            0,
            &mut queue_handle
        ),
        0
    );
    unsafe { (*feeder).queue = queue_handle };
    let out = audio_file::pcm(44100.0, 2, 16, false, false);
    assert_eq!(
        set_offline_render_format(queue_handle, &out as *const Asbd as *const u8, 0),
        0
    );
    let (mut first_buffer, mut second_buffer, mut target) = (0, 0, 0);
    assert_eq!(allocate_buffer(queue_handle, 4096, &mut first_buffer), 0);
    assert_eq!(allocate_buffer(queue_handle, 4096, &mut second_buffer), 0);
    assert_eq!(allocate_buffer(queue_handle, 4096 * 4, &mut target), 0);
    assert_eq!(start(queue_handle, 0), 0);
    // Primed with zero frames first, as Apple's sample code and FMOD do.
    assert_eq!(offline_render(queue_handle, std::ptr::null(), target, 0), 0);
    unsafe {
        fill(&mut *feeder, queue_handle, first_buffer);
        fill(&mut *feeder, queue_handle, second_buffer);
    }
    let mut samples: Vec<i16> = Vec::new();
    loop {
        assert_eq!(offline_render(queue_handle, std::ptr::null(), target, 4096), 0);
        let (size, data) = unsafe {
            (
                *((target + 0x10) as *const u32) as usize,
                *((target + 8) as *const usize),
            )
        };
        if size == 0 {
            break;
        }
        let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size) };
        samples.extend(bytes.chunks_exact(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])));
    }
    let frames = samples.len() / 2;
    assert!((22000..=22050).contains(&frames), "0.5 s at 44100 Hz: {frames} frames");
    assert!(
        samples.chunks_exact(2).all(|frame| frame[0] == frame[1]),
        "mono goes to both sides"
    );
    // 441 Hz keeps its pitch through the rate change: ~220 cycles.
    let crossings = samples
        .chunks_exact(2)
        .map(|frame| frame[0])
        .collect::<Vec<_>>()
        .windows(2)
        .filter(|window| window[0] < 0 && window[1] >= 0)
        .count();
    assert!((218..=222).contains(&crossings), "{crossings} cycles");
    let handed_back = unsafe { (*feeder).handed_back };
    assert!(
        handed_back >= 5,
        "every used buffer goes back to the game ({handed_back})"
    );
    // Reset hands an enqueued buffer back; enqueueing from that callback is refused.
    unsafe {
        (*feeder).at = 0;
        fill(&mut *feeder, queue_handle, first_buffer);
    }
    assert_eq!(reset(queue_handle), 0);
    unsafe { assert_eq!(((*feeder).handed_back, (*feeder).refused), (handed_back + 1, 1)) };
    // A buffer already taken out for decoding (as the playing thread does)
    // is still handed back by Reset, exactly once.
    unsafe { fill(&mut *feeder, queue_handle, first_buffer) };
    assert!(queue(queue_handle).unwrap().lock().pending.pop_front().is_some());
    assert_eq!(reset(queue_handle), 0);
    unsafe { assert_eq!((*feeder).handed_back, handed_back + 2) };
    assert_eq!(reset(queue_handle), 0);
    unsafe { assert_eq!((*feeder).handed_back, handed_back + 2, "handed back once") };
    // The time-pitch algorithm reads back before it is set (TimeDomain, iOS's default).
    let (mut value, mut size) = (0u32, 4u32);
    assert_eq!(
        get_property(
            queue_handle,
            four(b"qtpa"),
            &mut value as *mut u32 as *mut u8,
            &mut size
        ),
        0
    );
    assert_eq!(value, four(b"tido"));
    // Stop never reports success while a callback on another thread still runs: here the
    // callback stays until let go, and Stop's wait for it is over at once.
    let queue_ref = queue(queue_handle).unwrap();
    let (started, let_go) = (Arc::new(Gate::new()), Arc::new(Gate::new()));
    let (started_in_callback, let_go_in_callback) = (started.clone(), let_go.clone());
    let thread = std::thread::spawn(move || {
        deliver(&queue_ref, None, || {
            started_in_callback.open();
            let_go_in_callback.wait();
        })
    });
    started.wait();
    CALLBACK_WAIT_HERE.set(Duration::ZERO);
    assert_ne!(stop(queue_handle, 1), 0, "Stop said done while a callback ran");
    CALLBACK_WAIT_HERE.set(HANG_LIMIT);
    let_go.open();
    thread.join().unwrap();
    assert_eq!(stop(queue_handle, 1), 0);
    // Apple's property IDs: metering is kept and reads back; made-up IDs are refused.
    let on = 1u32;
    assert_eq!(
        set_property(queue_handle, four(b"aqme"), &on as *const u32 as *const u8, 4),
        0
    );
    assert_eq!(
        get_property(
            queue_handle,
            four(b"aqme"),
            &mut value as *mut u32 as *mut u8,
            &mut size
        ),
        0
    );
    assert_eq!(value, 1);
    assert_eq!(
        set_property(queue_handle, four(b"aqtp"), &on as *const u32 as *const u8, 4),
        INVALID_PROPERTY
    );
    // Dispose returns only after a callback running on another thread has finished.
    let queue_ref = queue(queue_handle).unwrap();
    let (started, disposing) = (Arc::new(Gate::new()), Arc::new(Gate::new()));
    let done = Arc::new(AtomicBool::new(false));
    let (started_in_callback, disposing_in_callback) = (started.clone(), disposing.clone());
    let done_flag = done.clone();
    let thread = std::thread::spawn(move || {
        deliver(&queue_ref, None, || {
            started_in_callback.open();
            // The callback ends only once Dispose is waiting for it.
            disposing_in_callback.wait();
            done_flag.store(true, Ordering::SeqCst);
        })
    });
    started.wait();
    open_when_blocking(&disposing);
    assert_eq!(dispose(queue_handle, 1), 0);
    assert!(done.load(Ordering::SeqCst), "dispose waited for the callback");
    thread.join().unwrap();
    assert_eq!(start(queue_handle, 0), PARAMETER, "a disposed queue is gone");
}

/// Builds a mono 16-bit WAV file containing `seconds` of a 441 Hz tone at `rate`.
fn wav(rate: u32, seconds: f64) -> Vec<u8> {
    let frames = (rate as f64 * seconds) as u32;
    let mut file = b"RIFF".to_vec();
    file.extend_from_slice(&(36 + frames * 2).to_le_bytes());
    file.extend_from_slice(b"WAVEfmt ");
    for field in [
        16u32.to_le_bytes(),
        (1u32 | (1 << 16)).to_le_bytes(),
        rate.to_le_bytes(),
        (rate * 2).to_le_bytes(),
        (2u32 | (16 << 16)).to_le_bytes(),
    ] {
        file.extend_from_slice(&field);
    }
    file.extend_from_slice(b"data");
    file.extend_from_slice(&(frames * 2).to_le_bytes());
    for i in 0..frames {
        let sample = ((i as f64 / rate as f64 * 441.0 * std::f64::consts::TAU).sin() * 12000.0) as i16;
        file.extend_from_slice(&sample.to_le_bytes());
    }
    file
}

/// Refills each finished buffer from the WAV payload like an FMOD audio callback.
extern "C" fn refill(user: usize, queue_handle: usize, buffer: usize) {
    let feeder = unsafe { &mut *(user as *mut Feeder) };
    feeder.handed_back += 1;
    fill(feeder, queue_handle, buffer);
}

fn fill(feeder: &mut Feeder, queue_handle: usize, buffer: usize) {
    let (capacity, data) = unsafe { (*(buffer as *const u32) as usize, *((buffer + 8) as *const usize)) };
    let take = capacity.min(feeder.data.len() - feeder.at);
    if take == 0 {
        return;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(feeder.data[feeder.at..].as_ptr(), data as *mut u8, take);
        *((buffer + 0x10) as *mut u32) = take as u32;
    }
    feeder.at += take;
    match enqueue_buffer(queue_handle, buffer, 0, std::ptr::null()) {
        0 => {}
        ENQUEUE_DURING_RESET => feeder.refused += 1,
        error => panic!("enqueue: {error}"),
    }
}
