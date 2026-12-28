//! Unit tests for OpenAL context cleanup, attenuation, buffer queuing, resampling, and PCM.
//!
//! Used by `cargo test` via `openal::openal_tests`. Exercises `openal` context, buffer, source,
//! and mixer internals directly without needing a hardware audio output device.
//!
//! Main parts, in order: context/attenuation/queue/resampling/format unit tests and a private
//! single-bin DFT tone amplitude helper.

use std::collections::HashMap;
use std::sync::Arc;

use super::buffers::{al_gen_buffers, al_is_buffer, convert};
use super::context::{alc_close_device, alc_create_context, alc_destroy_context, alc_open_device};
use super::mixer::{distance_gain, mix_source};
use super::sources::{al_gen_sources, al_is_source, play, processed};
use super::with_devices;
use super::{Listener, Samples, Source, AL_FORMAT_MONO8, AL_FORMAT_STEREO16, AL_INVERSE_DISTANCE_CLAMPED, AL_STOPPED};

/// A replacement context can still use the device's buffers, but owns its own sources.
#[own_test]
fn destroying_one_context_keeps_the_other_context_and_device_buffers() {
    let device = alc_open_device(std::ptr::null());
    let first = alc_create_context(device, std::ptr::null());
    let second = alc_create_context(device, std::ptr::null());
    assert_ne!(first, second);
    // Set the current context without starting hardware output.
    with_devices(|state| state.current = first);
    let (mut buffer, mut source) = (0u32, 0u32);
    al_gen_buffers(1, &mut buffer);
    al_gen_sources(1, &mut source);
    assert_eq!((al_is_buffer(buffer), al_is_source(source)), (1, 1));
    with_devices(|state| state.current = second);
    let mut other_source = 0;
    al_gen_sources(1, &mut other_source);
    alc_destroy_context(first);
    assert_eq!(
        (al_is_buffer(buffer), al_is_source(source), al_is_source(other_source)),
        (1, 0, 1)
    );
    alc_destroy_context(second);
    assert_eq!(alc_close_device(device), 1);
}

#[own_test]
fn inverse_clamped_distance_halves_at_twice_the_reference() {
    let source = Source {
        reference_distance: 1.0,
        rolloff: 1.0,
        ..Source::default()
    };
    assert_eq!(distance_gain(AL_INVERSE_DISTANCE_CLAMPED, 0.5, &source), 1.0);
    assert!((distance_gain(AL_INVERSE_DISTANCE_CLAMPED, 2.0, &source) - 0.5).abs() < 1e-6);
    assert_eq!(distance_gain(0, 100.0, &source), 1.0);
}

#[own_test]
fn queued_buffers_play_in_order_and_are_processed() {
    let mut buffers = HashMap::new();
    buffers.insert(
        1,
        Arc::new(Samples {
            data: vec![0.5; 4],
            channels: 1,
            rate: 100.0,
            bits: 16,
        }),
    );
    buffers.insert(
        2,
        Arc::new(Samples {
            data: vec![-0.5; 4],
            channels: 1,
            rate: 100.0,
            bits: 16,
        }),
    );
    let listener = Listener {
        position: [0.0; 3],
        velocity: [0.0; 3],
        at: [0.0, 0.0, -1.0],
        up: [0.0, 1.0, 0.0],
        gain: 1.0,
    };
    let mut source = Source {
        queue: [1, 2].into_iter().collect(),
        relative: true,
        ..Source::default()
    };
    play(&mut source);
    let mut out = vec![0.0; 12];
    mix_source(
        &mut source,
        &buffers,
        &listener,
        AL_INVERSE_DISTANCE_CLAMPED,
        &mut out,
        6,
        100.0,
    );
    assert_eq!(&out[..8], &[0.5; 8]);
    assert_eq!(&out[8..12], &[-0.5; 4]);
    assert_eq!(processed(&source), 1);
    let mut out = vec![0.0; 12];
    mix_source(
        &mut source,
        &buffers,
        &listener,
        AL_INVERSE_DISTANCE_CLAMPED,
        &mut out,
        6,
        100.0,
    );
    assert_eq!(source.state, AL_STOPPED);
    assert_eq!(processed(&source), 2);
}

/// Verifies a 22050 Hz tone resampled to 48000 Hz keeps its 8 kHz component without aliasing.
///
/// Linear interpolation dulls the 8 kHz tone (~4 dB) and leaves a 14050 Hz mirror tone only
/// ~14 dB down; windowed-sinc resampling suppresses the mirror below -60 dB.
#[own_test]
fn slow_rate_sound_keeps_its_highs_and_gains_no_mirror_tone() {
    let rate = 22050.0;
    let data: Vec<f32> = (0..22050)
        .map(|index| 0.5 * (2.0 * std::f64::consts::PI * 8000.0 * index as f64 / rate).sin() as f32)
        .collect();
    let mut buffers = HashMap::new();
    buffers.insert(
        1,
        Arc::new(Samples {
            data,
            channels: 1,
            rate,
            bits: 16,
        }),
    );
    let listener = Listener {
        position: [0.0; 3],
        velocity: [0.0; 3],
        at: [0.0, 0.0, -1.0],
        up: [0.0, 1.0, 0.0],
        gain: 1.0,
    };
    let mut source = Source {
        queue: [1].into_iter().collect(),
        relative: true,
        ..Source::default()
    };
    play(&mut source);
    let mut out = vec![0.0; 2 * 24000];
    mix_source(
        &mut source,
        &buffers,
        &listener,
        AL_INVERSE_DISTANCE_CLAMPED,
        &mut out,
        24000,
        48000.0,
    );
    // 0.1 s from the middle, left channel (10 Hz bins: both tones exact).
    let left: Vec<f32> = out.chunks(2).skip(12000).take(4800).map(|frame| frame[0]).collect();
    let kept = tone(&left, 48000.0, 8000.0);
    let mirror = tone(&left, 48000.0, 14050.0);
    assert!((kept / 0.5 - 1.0).abs() < 0.06, "8 kHz tone at {kept:.4} (wanted 0.5)");
    assert!(
        mirror < 0.5 * 1e-3,
        "mirror tone at {mirror:.5} ({:.1} dB)",
        20.0 * (mirror / 0.5).log10()
    );
}

#[own_test]
fn eight_and_sixteen_bit_samples_convert() {
    let samples = convert(AL_FORMAT_STEREO16, [0x00, 0x40, 0x00, 0xC0].as_ptr(), 4, 22050).unwrap();
    assert_eq!(samples.data, vec![0.5, -0.5]);
    assert_eq!(samples.frames(), 1);
    let samples = convert(AL_FORMAT_MONO8, [128u8, 255].as_ptr(), 2, 8000).unwrap();
    assert_eq!(samples.data[0], 0.0);
    assert!(convert(0x1234, std::ptr::null(), 0, 8000).is_err());
}

/// Amplitude of `frequency` in mono `samples` (an exact bin of the window).
fn tone(samples: &[f32], rate: f64, frequency: f64) -> f64 {
    let (mut real, mut imag) = (0.0, 0.0);
    for (index, sample) in samples.iter().enumerate() {
        let angle = 2.0 * std::f64::consts::PI * frequency * index as f64 / rate;
        real += *sample as f64 * angle.cos();
        imag += *sample as f64 * angle.sin();
    }
    2.0 * (real * real + imag * imag).sqrt() / samples.len() as f64
}
