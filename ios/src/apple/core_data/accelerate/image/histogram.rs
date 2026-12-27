//! vImage histograms: counting, equalization, specification and both contrast stretches.
//!
//! Used by `super::register`. Uses `super` for buffers and `loader::symbols`.
//!
//! Float images are counted in equal bins between a minimum and maximum; 8-bit ones have 256 bins.
//!
//! Main parts, in order: the bins, counting, the per-channel plans, rewriting an image through them, and
//! `register`.

use super::{status, Buffer, Sample, INVALID_PARAMETER, NULL_POINTER_ARGUMENT, ROI_LARGER_THAN_INPUT};
use crate::loader::symbols::Registry;

#[derive(Clone, Copy)]
struct Bins {
    count: usize,
    lowest: f32,
    highest: f32,
    /// Whether samples are whole numbers that are their own bin.
    whole: bool,
}

const BYTES: Bins = Bins {
    count: 256,
    lowest: 0.0,
    highest: 255.0,
    whole: true,
};

impl Bins {
    fn floating(count: u32, lowest: f32, highest: f32) -> Result<Bins, isize> {
        if count == 0 || count > 1 << 24 || highest <= lowest || highest.is_nan() || lowest.is_nan() {
            return Err(INVALID_PARAMETER);
        }
        Ok(Bins {
            count: count as usize,
            lowest,
            highest,
            whole: false,
        })
    }

    #[inline(always)]
    fn of(&self, value: f32) -> usize {
        if self.whole {
            return value as usize;
        }
        let place = (value - self.lowest) / (self.highest - self.lowest) * self.count as f32;
        (place as usize).min(self.count - 1)
    }

    fn value(&self, bin: usize) -> f32 {
        self.lowest + bin as f32 * (self.highest - self.lowest) / (self.count.max(2) - 1) as f32
    }
}

unsafe fn counted<S: Sample>(image: &Buffer, channels: usize, bins: Bins) -> Vec<Vec<u64>> {
    let mut counts = vec![vec![0u64; bins.count]; channels];
    for y in 0..image.height {
        let row = image.row(y).cast::<S>();
        for x in 0..image.width {
            for (channel, count) in counts.iter_mut().enumerate() {
                count[bins.of(row.add(x * channels + channel).read_unaligned().value())] += 1;
            }
        }
    }
    counts
}

/// Writes each channel's counts where the program's array of `C` pointers says.
unsafe fn give_counts<S: Sample, const CHANNELS: usize>(
    source: *const Buffer,
    histograms: [*mut usize; CHANNELS],
    bins: Bins,
) -> Result<(), isize> {
    let source = Buffer::read(source, size_of::<S>() * CHANNELS)?;
    for (histogram, counts) in histograms.into_iter().zip(counted::<S>(&source, CHANNELS, bins)) {
        if histogram.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        for (bin, count) in counts.into_iter().enumerate() {
            histogram.add(bin).write_unaligned(count as usize);
        }
    }
    Ok(())
}

/// The new bin of each old one.
type Plan = Vec<usize>;

fn equalize(counts: &[u64]) -> Plan {
    let total: u64 = counts.iter().sum::<u64>().max(1);
    let top = (counts.len() - 1) as u64;
    let mut running = 0;
    counts
        .iter()
        .map(|&count| {
            running += count;
            ((running * top + total / 2) / total) as usize
        })
        .collect()
}

/// Maps each bin to the first bin of `wanted` that reaches the same share of pixels.
fn specify(counts: &[u64], wanted: &[u64]) -> Plan {
    let total = counts.iter().sum::<u64>().max(1) as f64;
    let wanted_total = wanted.iter().sum::<u64>().max(1) as f64;
    let mut reached = wanted.first().copied().unwrap_or(0) as f64 / wanted_total;
    let (mut place, mut running) = (0, 0);
    counts
        .iter()
        .map(|&count| {
            running += count;
            let share = running as f64 / total;
            while reached + 1.0e-9 < share && place + 1 < wanted.len() {
                place += 1;
                reached += wanted[place] as f64 / wanted_total;
            }
            place
        })
        .collect()
}

/// Spreads the bins from `low` to `high` over the whole range.
fn stretch(count: usize, low: usize, high: usize) -> Plan {
    (0..count)
        .map(|bin| {
            if high <= low {
                return bin;
            }
            let span = high - low;
            (bin.clamp(low, high) - low) * (count - 1) / span
        })
        .collect()
}

/// Stretches after letting `below` and `above` percent of pixels saturate at the ends.
fn ends_in(counts: &[u64], below: u32, above: u32) -> Plan {
    let total: u64 = counts.iter().sum();
    let allowed = |percent: u32| total * u64::from(percent.min(100)) / 100;
    // The first bin whose running count, from one end, passes the share allowed to saturate.
    fn past(counts: &[u64], allowed: u64, mut bins: impl Iterator<Item = usize>) -> Option<usize> {
        let mut running = 0;
        bins.find(|&bin| {
            running += counts[bin];
            running > allowed
        })
    }
    let low = past(counts, allowed(below), 0..counts.len()).unwrap_or(0);
    let high = past(counts, allowed(above), (0..counts.len()).rev()).unwrap_or(counts.len() - 1);
    stretch(counts.len(), low, high)
}

fn full_stretch(counts: &[u64]) -> Plan {
    ends_in(counts, 0, 0)
}

/// Rewrites the source through one plan per channel.
unsafe fn remap<S: Sample, const CHANNELS: usize>(
    source: *const Buffer,
    target: *const Buffer,
    bins: Bins,
    plan: impl Fn(usize, &[u64]) -> Plan,
) -> Result<(), isize> {
    let source = Buffer::read(source, size_of::<S>() * CHANNELS)?;
    let target = Buffer::read(target, size_of::<S>() * CHANNELS)?;
    if target.width > source.width || target.height > source.height {
        return Err(ROI_LARGER_THAN_INPUT);
    }
    let plans: Vec<Plan> = counted::<S>(&source, CHANNELS, bins)
        .iter()
        .enumerate()
        .map(|(channel, counts)| plan(channel, counts))
        .collect();
    for y in 0..target.height {
        let input = source.row(y).cast::<S>();
        let output = target.row(y).cast::<S>();
        for x in 0..target.width {
            for (channel, plan) in plans.iter().enumerate() {
                let bin = bins.of(input.add(x * CHANNELS + channel).read_unaligned().value());
                output
                    .add(x * CHANNELS + channel)
                    .write_unaligned(S::from_value(bins.value(plan[bin])));
            }
        }
    }
    Ok(())
}

unsafe fn wanted_of(histogram: *const usize, count: usize) -> Result<Vec<u64>, isize> {
    if histogram.is_null() {
        return Err(NULL_POINTER_ARGUMENT);
    }
    Ok((0..count)
        .map(|bin| histogram.add(bin).read_unaligned() as u64)
        .collect())
}

unsafe extern "C" fn count_planar(source: *const Buffer, histogram: *mut usize, flags: u32) -> isize {
    status(flags, || give_counts::<u8, 1>(source, [histogram], BYTES))
}

unsafe extern "C" fn count_chunky(source: *const Buffer, histograms: *const [*mut usize; 4], flags: u32) -> isize {
    status(flags, || {
        if histograms.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        give_counts::<u8, 4>(source, histograms.read_unaligned(), BYTES)
    })
}

unsafe extern "C" fn count_planar_floats(
    source: *const Buffer,
    histogram: *mut usize,
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        give_counts::<f32, 1>(source, [histogram], Bins::floating(entries, lowest, highest)?)
    })
}

unsafe extern "C" fn count_chunky_floats(
    source: *const Buffer,
    histograms: *const [*mut usize; 4],
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        if histograms.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let bins = Bins::floating(entries, lowest, highest)?;
        give_counts::<f32, 4>(source, histograms.read_unaligned(), bins)
    })
}

/// Equalization (`STRETCH` false) or contrast stretch of bytes.
unsafe extern "C" fn adjust<const CHANNELS: usize, const STRETCH: bool>(
    source: *const Buffer,
    target: *const Buffer,
    flags: u32,
) -> isize {
    let plan = if STRETCH { full_stretch } else { equalize };
    status(flags, || {
        remap::<u8, CHANNELS>(source, target, BYTES, |_, counts| plan(counts))
    })
}

unsafe extern "C" fn adjust_floats<const CHANNELS: usize, const STRETCH: bool>(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    let plan = if STRETCH { full_stretch } else { equalize };
    status(flags, || {
        let bins = Bins::floating(entries, lowest, highest)?;
        remap::<f32, CHANNELS>(source, target, bins, |_, counts| plan(counts))
    })
}

unsafe extern "C" fn specify_planar(
    source: *const Buffer,
    target: *const Buffer,
    histogram: *const usize,
    flags: u32,
) -> isize {
    status(flags, || {
        let wanted = wanted_of(histogram, 256)?;
        remap::<u8, 1>(source, target, BYTES, |_, counts| specify(counts, &wanted))
    })
}

unsafe extern "C" fn specify_chunky(
    source: *const Buffer,
    target: *const Buffer,
    histograms: *const [*const usize; 4],
    flags: u32,
) -> isize {
    status(flags, || {
        if histograms.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let mut wanted = Vec::new();
        for histogram in histograms.read_unaligned() {
            wanted.push(wanted_of(histogram, 256)?);
        }
        remap::<u8, 4>(source, target, BYTES, |channel, counts| {
            specify(counts, &wanted[channel])
        })
    })
}

unsafe extern "C" fn specify_planar_floats(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    histogram: *const usize,
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        let bins = Bins::floating(entries, lowest, highest)?;
        let wanted = wanted_of(histogram, bins.count)?;
        remap::<f32, 1>(source, target, bins, |_, counts| specify(counts, &wanted))
    })
}

unsafe extern "C" fn specify_chunky_floats(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    histograms: *const [*const usize; 4],
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        if histograms.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let bins = Bins::floating(entries, lowest, highest)?;
        let mut wanted = Vec::new();
        for histogram in histograms.read_unaligned() {
            wanted.push(wanted_of(histogram, bins.count)?);
        }
        remap::<f32, 4>(source, target, bins, |channel, counts| {
            specify(counts, &wanted[channel])
        })
    })
}

unsafe extern "C" fn ends_in_planar(
    source: *const Buffer,
    target: *const Buffer,
    below: u32,
    above: u32,
    flags: u32,
) -> isize {
    status(flags, || {
        remap::<u8, 1>(source, target, BYTES, |_, counts| ends_in(counts, below, above))
    })
}

unsafe extern "C" fn ends_in_chunky(
    source: *const Buffer,
    target: *const Buffer,
    below: *const [u32; 4],
    above: *const [u32; 4],
    flags: u32,
) -> isize {
    status(flags, || {
        if below.is_null() || above.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let (below, above) = (below.read_unaligned(), above.read_unaligned());
        remap::<u8, 4>(source, target, BYTES, |channel, counts| {
            ends_in(counts, below[channel], above[channel])
        })
    })
}

unsafe extern "C" fn ends_in_planar_floats(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    below: u32,
    above: u32,
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        let bins = Bins::floating(entries, lowest, highest)?;
        remap::<f32, 1>(source, target, bins, |_, counts| ends_in(counts, below, above))
    })
}

unsafe extern "C" fn ends_in_chunky_floats(
    source: *const Buffer,
    target: *const Buffer,
    _temporary: usize,
    below: *const [u32; 4],
    above: *const [u32; 4],
    entries: u32,
    lowest: f32,
    highest: f32,
    flags: u32,
) -> isize {
    status(flags, || {
        if below.is_null() || above.is_null() {
            return Err(NULL_POINTER_ARGUMENT);
        }
        let (below, above) = (below.read_unaligned(), above.read_unaligned());
        let bins = Bins::floating(entries, lowest, highest)?;
        remap::<f32, 4>(source, target, bins, |channel, counts| {
            ends_in(counts, below[channel], above[channel])
        })
    })
}

/// Registers the histogram functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("HistogramCalculation_Planar8", count_planar as usize),
        ("HistogramCalculation_ARGB8888", count_chunky as usize),
        ("HistogramCalculation_PlanarF", count_planar_floats as usize),
        ("HistogramCalculation_ARGBFFFF", count_chunky_floats as usize),
        ("Equalization_Planar8", adjust::<1, false> as usize),
        ("Equalization_ARGB8888", adjust::<4, false> as usize),
        ("Equalization_PlanarF", adjust_floats::<1, false> as usize),
        ("Equalization_ARGBFFFF", adjust_floats::<4, false> as usize),
        ("ContrastStretch_Planar8", adjust::<1, true> as usize),
        ("ContrastStretch_ARGB8888", adjust::<4, true> as usize),
        ("ContrastStretch_PlanarF", adjust_floats::<1, true> as usize),
        ("ContrastStretch_ARGBFFFF", adjust_floats::<4, true> as usize),
        ("HistogramSpecification_Planar8", specify_planar as usize),
        ("HistogramSpecification_ARGB8888", specify_chunky as usize),
        ("HistogramSpecification_PlanarF", specify_planar_floats as usize),
        ("HistogramSpecification_ARGBFFFF", specify_chunky_floats as usize),
        ("EndsInContrastStretch_Planar8", ends_in_planar as usize),
        ("EndsInContrastStretch_ARGB8888", ends_in_chunky as usize),
        ("EndsInContrastStretch_PlanarF", ends_in_planar_floats as usize),
        ("EndsInContrastStretch_ARGBFFFF", ends_in_chunky_floats as usize),
    ] {
        registry.function(&format!("vImage{name}"), function);
    }
}
