//! Band-limited windowed-sinc resampling for reading audio between sample frames.
//!
//! Used by `engine::rate_reader` and by `openal::mixer` so lower-rate sounds played at the output rate keep their high
//! frequencies without adding aliased mirror tones. Uses only `std::sync::OnceLock`.
//!
//! Main parts, in order: filter constants, public resampling entry points (`reach`, `read_slice`, `read`),
//! private Kaiser-windowed sinc lookup table and Bessel helpers, and unit tests.

use std::sync::OnceLock;

/// Zero crossings of the sinc on each side.
const ZEROS: usize = 32;
/// Table points per sample.
const STEPS: usize = 256;
/// Passband as a share of the lower rate's half (room for the filter's slope).
const PASS: f64 = 0.9;
/// Kaiser window shape parameter (~70 dB stopband attenuation).
const KAISER_BETA: f64 = 7.0;
/// Convergence threshold for the modified Bessel series.
const BESSEL_TOLERANCE: f64 = 1e-12;
/// Minimum total filter weight before normalizing the accumulated frame.
const MIN_WEIGHT_SUM: f32 = 1e-6;

/// Frames the filter looks at on each side of a place when moving `step` input frames each time.
pub fn reach(step: f64) -> usize {
    (ZEROS as f64 / (PASS * (1.0 / step).min(1.0))).ceil() as usize
}

/// Reads directly from one interleaved sample slice using the same sums as `read`.
///
/// Supports 1 or 2 interleaved channels and returns `None` when the filter reaches past either
/// end of `data`, letting the caller fall back to `read` with neighboring buffers. Mixing calls
/// this fast path for nearly every output frame (~70 taps each).
pub fn read_slice(data: &[f32], channels: usize, at: f64, step: f64) -> Option<(f32, f32)> {
    let scale = PASS * (1.0 / step).min(1.0);
    let reach = reach(step) as isize;
    let base = at.floor() as isize;
    let (first, last) = (base - reach + 1, base + reach);
    let frames = (data.len() / channels) as isize;
    if first < 0 || last >= frames {
        return None;
    }
    let table = table();
    let (mut left, mut right, mut total) = (0.0f32, 0.0f32, 0.0f32);
    for i in first..=last {
        let x = ((at - i as f64) * scale).abs() * STEPS as f64;
        let index = x as usize;
        if index >= ZEROS * STEPS {
            continue;
        }
        let part = (x - index as f64) as f32;
        let weight = table[index] + (table[index + 1] - table[index]) * part;
        if weight != 0.0 {
            let (sample_left, sample_right) = if channels == 2 {
                (data[i as usize * 2], data[i as usize * 2 + 1])
            } else {
                (data[i as usize], data[i as usize])
            };
            left += sample_left * weight;
            right += sample_right * weight;
            total += weight;
        }
    }
    Some(if total.abs() > MIN_WEIGHT_SUM {
        (left / total, right / total)
    } else {
        (0.0, 0.0)
    })
}

/// Reads a sound at input position `at` when moving `step` input frames per output frame.
///
/// Calls `frame(i)` for each contributing input frame (zero outside the sound) and returns the
/// interpolated stereo `(left, right)` pair.
pub fn read(at: f64, step: f64, frame: impl Fn(isize) -> (f32, f32)) -> (f32, f32) {
    // Faster than the output: cut below the output's half rate instead.
    let scale = PASS * (1.0 / step).min(1.0);
    let reach = reach(step) as isize;
    let base = at.floor() as isize;
    let (mut left, mut right, mut total) = (0.0f32, 0.0f32, 0.0f32);
    for i in base - reach + 1..=base + reach {
        let weight = kernel((at - i as f64) * scale);
        if weight != 0.0 {
            let (sample_left, sample_right) = frame(i);
            left += sample_left * weight;
            right += sample_right * weight;
            total += weight;
        }
    }
    // Weights sum to ~1; dividing removes the small ripple between positions.
    if total.abs() > MIN_WEIGHT_SUM {
        (left / total, right / total)
    } else {
        (0.0, 0.0)
    }
}

/// Returns the precomputed Kaiser-windowed sinc table from `0` to `ZEROS`.
fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..=ZEROS * STEPS + 1)
            .map(|i| {
                let x = i as f64 / STEPS as f64;
                let sinc = if x == 0.0 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                let ratio = (x / ZEROS as f64).min(1.0);
                (sinc * bessel_i0(KAISER_BETA * (1.0 - ratio * ratio).sqrt()) / bessel_i0(KAISER_BETA)) as f32
            })
            .collect()
    })
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut step_index) = (1.0, 1.0, 1.0);
    while term > sum * BESSEL_TOLERANCE {
        let half = x / (2.0 * step_index);
        term *= half * half;
        sum += term;
        step_index += 1.0;
    }
    sum
}

fn kernel(x: f64) -> f32 {
    let at = x.abs() * STEPS as f64;
    let index = at as usize;
    let table = table();
    if index >= ZEROS * STEPS {
        return 0.0;
    }
    let part = (at - index as f64) as f32;
    table[index] + (table[index + 1] - table[index]) * part
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// Verifies `read_slice` matches `read` across channels, positions, and rates.
    ///
    /// Also checks that `read_slice` returns `None` whenever the filter reaches past either end
    /// of the slice.
    #[own_test]
    fn reading_straight_from_buffer_matches_read() {
        let mut seed = 12345u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f64 / (1u64 << 31) as f64) as f32 * 2.0 - 1.0
        };
        for channels in [1usize, 2] {
            let frames = 3000;
            let data: Vec<f32> = (0..frames * channels).map(|_| next()).collect();
            let frame = |i: isize| -> (f32, f32) {
                if !(0..frames as isize).contains(&i) {
                    return (0.0, 0.0);
                }
                let index = i as usize;
                if channels == 2 {
                    (data[index * 2], data[index * 2 + 1])
                } else {
                    (data[index], data[index])
                }
            };
            for step in [22050.0 / 48000.0, 44100.0 / 48000.0, 0.7, 1.3, 2.0] {
                let mut at = 0.0;
                let (mut fast, mut declined) = (0, 0);
                while at < frames as f64 {
                    let want = read(at, step, frame);
                    match read_slice(&data, channels, at, step) {
                        Some(got) => {
                            assert_eq!(got, want, "channels {channels}, step {step}, at {at}");
                            fast += 1;
                        }
                        None => declined += 1,
                    }
                    at += step * 1.37;
                }
                assert!(
                    fast > declined * 5,
                    "most reads are straight ones: {fast} vs {declined}"
                );
                assert_eq!(
                    read_slice(&data, channels, 1.5, step),
                    None,
                    "the filter reaches before the start"
                );
                assert_eq!(
                    read_slice(&data, channels, frames as f64 - 1.5, step),
                    None,
                    "and past the end"
                );
            }
        }
    }
}
