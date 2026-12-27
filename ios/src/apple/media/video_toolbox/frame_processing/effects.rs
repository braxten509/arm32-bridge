//! Image math for frame processing: interpolation, motion blur, sharpening scale, and denoising.
//!
//! Used by `super::processor`. Uses `super::super::{motion, pictures}`.
//!
//! Main parts, in order: `between`, `blurred`, `enlarged`, `cleaned`.

use super::super::motion::Field;
use super::super::pictures::{self, Picture};

fn mix(first: [u8; 4], second: [u8; 4], part: f32) -> [u8; 4] {
    let mut color = [0; 4];
    for channel in 0..4 {
        let value = f32::from(first[channel]) * (1.0 - part) + f32::from(second[channel]) * part;
        color[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
    color
}

/// A picture of the same size whose every pixel is what `color` says.
fn painted(width: usize, height: usize, color: impl Fn(usize, usize) -> [u8; 4]) -> Picture {
    let mut made = Picture::new(width, height);
    for y in 0..height {
        for x in 0..width {
            made.set_pixel(x, y, color(x, y));
        }
    }
    made
}

/// The frame `phase` of the way from `before` to `after`; `motion` says where each block of
/// `after` was in `before`.
pub(super) fn between(before: &Picture, after: &Picture, motion: &Field, phase: f32) -> Picture {
    painted(after.width, after.height, |x, y| {
        let (dx, dy) = motion.at(x, y);
        let early = pictures::sample(before, x as f32 + dx * phase, y as f32 + dy * phase);
        let rest = 1.0 - phase;
        let late = pictures::sample(after, x as f32 - dx * rest, y as f32 - dy * rest);
        mix(early, late, phase.clamp(0.0, 1.0))
    })
}

/// Smears each pixel along its motion, as a shutter left open for `strength` percent would.
pub(super) fn blurred(frame: &Picture, motion: &Field, strength: f32) -> Picture {
    const STEPS: i32 = 4;
    // A whole shutter covers one frame's motion, half of it to each side.
    let reach = (strength / 100.0).clamp(0.0, 1.0) / 2.0;
    painted(frame.width, frame.height, |x, y| {
        let (dx, dy) = motion.at(x, y);
        let mut sum = [0u32; 4];
        for step in -STEPS..=STEPS {
            let along = reach * step as f32 / STEPS as f32;
            let color = pictures::sample(frame, x as f32 + dx * along, y as f32 + dy * along);
            for channel in 0..4 {
                sum[channel] += u32::from(color[channel]);
            }
        }
        sum.map(|total| (total / (2 * STEPS as u32 + 1)) as u8)
    })
}

/// Resizes and then brings back the edges resizing softens.
pub(super) fn enlarged(frame: &Picture, width: usize, height: usize) -> Picture {
    let soft = pictures::resized(frame, width, height);
    painted(width, height, |x, y| {
        let around = [
            soft.pixel(x.saturating_sub(1), y),
            soft.pixel((x + 1).min(width - 1), y),
            soft.pixel(x, y.saturating_sub(1)),
            soft.pixel(x, (y + 1).min(height - 1)),
        ];
        let mut color = soft.pixel(x, y);
        for (channel, value) in color.iter_mut().enumerate().take(3) {
            let mean = around.iter().map(|pixel| f32::from(pixel[channel])).sum::<f32>() / 4.0;
            let sharp = f32::from(*value) + (f32::from(*value) - mean) * 0.5;
            *value = sharp.round().clamp(0.0, 255.0) as u8;
        }
        color
    })
}

/// Averages in what the neighbouring frames show at the same spot, where they agree with `frame`.
pub(super) fn cleaned(frame: &Picture, neighbours: &[(Picture, Field)], strength: f32) -> Picture {
    let strength = strength.clamp(0.0, 1.0);
    // Differences up to this count as noise, larger ones as real change.
    let noise = 8 + (strength * 32.0) as u8;
    painted(frame.width, frame.height, |x, y| {
        let current = frame.pixel(x, y);
        let mut sum = current.map(u32::from);
        let mut count = 1;
        for (other, motion) in neighbours {
            let (dx, dy) = motion.at(x, y);
            let moved = pictures::sample(other, x as f32 + dx, y as f32 + dy);
            if moved.iter().zip(current).all(|(&one, two)| one.abs_diff(two) <= noise) {
                for channel in 0..4 {
                    sum[channel] += u32::from(moved[channel]);
                }
                count += 1;
            }
        }
        mix(current, sum.map(|total| (total / count) as u8), strength)
    })
}
