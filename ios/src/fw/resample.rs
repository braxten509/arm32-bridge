//! Band-limited resampling: the weights a real mixer uses (a windowed sinc)
//! to read a sound between its samples, so a slow-rate sound played at the
//! output's rate neither loses its highs nor gains mirror tones above them.

use std::sync::OnceLock;

/// Zero crossings of the sinc on each side.
const ZEROS: usize = 32;
/// Table points per sample.
const STEPS: usize = 256;
/// Passband as a share of the lower rate's half (room for the filter's slope).
const PASS: f64 = 0.9;

/// The windowed sinc from 0 to ZEROS (Kaiser window, beta 7: ~70 dB down).
fn table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let beta = 7.0;
        (0..=ZEROS * STEPS + 1)
            .map(|i| {
                let x = i as f64 / STEPS as f64;
                let sinc = if x == 0.0 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let r = (x / ZEROS as f64).min(1.0);
                (sinc * bessel_i0(beta * (1.0 - r * r).sqrt()) / bessel_i0(beta)) as f32
            })
            .collect()
    })
}

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 {
        term *= (x / (2.0 * k)) * (x / (2.0 * k));
        sum += term;
        k += 1.0;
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

/// `read` straight from one buffer's samples (`channels` 1 or 2,
/// interleaved), the same sums in the same order: None when the filter
/// reaches past the buffer's ends (then `read` with the neighbours).
/// Mixing calls this for nearly every output frame, ~70 taps each.
pub fn read_slice(data: &[f32], channels: usize, at: f64, step: f64) -> Option<(f32, f32)> {
    let scale = PASS * (1.0 / step).min(1.0);
    let reach = (ZEROS as f64 / scale).ceil() as isize;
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
            let (l, r) = if channels == 2 {
                (data[i as usize * 2], data[i as usize * 2 + 1])
            } else {
                (data[i as usize], data[i as usize])
            };
            left += l * weight;
            right += r * weight;
            total += weight;
        }
    }
    Some(if total.abs() > 1e-6 { (left / total, right / total) } else { (0.0, 0.0) })
}

/// Reads a sound at input position `at` (in its frames) when it moves `step`
/// input frames per output frame; `frame(i)` gives frame `i` (any i, zero
/// outside the sound). Returns (left, right).
pub fn read(at: f64, step: f64, frame: impl Fn(isize) -> (f32, f32)) -> (f32, f32) {
    // Faster than the output: cut below the output's half rate instead.
    let scale = PASS * (1.0 / step).min(1.0);
    let reach = (ZEROS as f64 / scale).ceil() as isize;
    let base = at.floor() as isize;
    let (mut left, mut right, mut total) = (0.0f32, 0.0f32, 0.0f32);
    for i in base - reach + 1..=base + reach {
        let weight = kernel((at - i as f64) * scale);
        if weight != 0.0 {
            let (l, r) = frame(i);
            left += l * weight;
            right += r * weight;
            total += weight;
        }
    }
    // Weights sum to ~1; dividing removes the small ripple between positions.
    if total.abs() > 1e-6 {
        (left / total, right / total)
    } else {
        (0.0, 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `read_slice` (straight from a buffer's samples) gives exactly what
    /// `read` gives, mono and stereo, at many positions and rates; it
    /// declines (None) when the filter reaches past the buffer's ends.
    #[test]
    fn reading_straight_from_a_buffer_matches_read() {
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
                let i = i as usize;
                if channels == 2 { (data[i * 2], data[i * 2 + 1]) } else { (data[i], data[i]) }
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
                assert!(fast > declined * 5, "most reads are straight ones: {fast} vs {declined}");
                assert_eq!(read_slice(&data, channels, 1.5, step), None, "the filter reaches before the start");
                assert_eq!(read_slice(&data, channels, frames as f64 - 1.5, step), None, "and past the end");
            }
        }
    }
}
