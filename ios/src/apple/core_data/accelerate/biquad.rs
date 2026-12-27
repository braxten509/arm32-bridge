//! vDSP's biquad filters: one channel with the caller's delay line, or many channels with their own.
//!
//! Used by `super::register`. Uses `super::samples`.
//!
//! A section's five coefficients are `b0 b1 b2 a1 a2`, always kept as doubles.
//!
//! Main parts, in order: the single channel filter and its setup, the multichannel setup and its
//! settings, running the multichannel filter, and `register`.

use super::samples::{at, put, Real};
use crate::loader::symbols::Registry;

const COEFFICIENTS: usize = 5;

/// `vDSP_biquad_Setup`: the sections of a single channel filter.
struct Cascade {
    sections: Vec<[f64; COEFFICIENTS]>,
}

/// One section of one channel of a multichannel filter.
#[derive(Clone, Copy, Default)]
struct Section {
    coefficients: [f64; COEFFICIENTS],
    target: [f64; COEFFICIENTS],
    /// The last two inputs and outputs: x1, x2, y1, y2.
    history: [f64; 4],
    /// How much of the old coefficient stays after each sample; 0 once the target is reached.
    rate: f64,
    threshold: f64,
    active: bool,
}

impl Section {
    /// Moves the coefficients one sample toward their targets.
    #[inline(always)]
    fn glide(&mut self) {
        if self.rate == 0.0 {
            return;
        }
        let mut arrived = true;
        for (value, &target) in self.coefficients.iter_mut().zip(&self.target) {
            *value = *value * self.rate + target * (1.0 - self.rate);
            if (*value - target).abs() <= self.threshold {
                *value = target;
            } else {
                arrived = false;
            }
        }
        if arrived {
            self.rate = 0.0;
        }
    }

    #[inline(always)]
    fn step(&mut self, input: f64) -> f64 {
        self.glide();
        if !self.active {
            return input;
        }
        let [b0, b1, b2, a1, a2] = self.coefficients;
        let [x1, x2, y1, y2] = self.history;
        let output = b0 * input + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
        self.history = [input, x1, output, y1];
        output
    }
}

/// `vDSP_biquadm_Setup`: sections by channels, stored section after section.
struct Bank {
    channels: usize,
    sections: Vec<Section>,
}

/// How many channels a `vDSP_biquadm_Setup` runs: callers hand over one address for each.
pub fn bank_channels(setup: usize) -> usize {
    // A setup is what `bank_create` boxed; games pass it back unchanged.
    unsafe { (setup as *const Bank).as_ref() }.map_or(0, |bank| bank.channels)
}

unsafe fn read_coefficients<T: Real>(source: *const T, place: usize) -> [f64; COEFFICIENTS] {
    std::array::from_fn(|part| at(source, 1, place * COEFFICIENTS + part).double())
}

extern "C" fn cascade_create(coefficients: *const f64, sections: usize) -> *mut Cascade {
    if coefficients.is_null() || sections == 0 {
        return std::ptr::null_mut();
    }
    let sections = (0..sections)
        .map(|section| unsafe { read_coefficients(coefficients, section) })
        .collect();
    Box::into_raw(Box::new(Cascade { sections }))
}

extern "C" fn cascade_destroy(setup: *mut Cascade) {
    if !setup.is_null() {
        unsafe { drop(Box::from_raw(setup)) };
    }
}

extern "C" fn cascade_set<T: Real>(setup: *mut Cascade, coefficients: *const T, start: usize, count: usize) {
    let Some(setup) = (unsafe { setup.as_mut() }) else {
        return;
    };
    for (offset, section) in setup.sections.iter_mut().skip(start).take(count).enumerate() {
        *section = unsafe { read_coefficients(coefficients, offset) };
    }
}

/// `delay` holds two past values for the input and for the output of every section: `2 * sections + 2`.
extern "C" fn cascade_run<T: Real>(
    setup: *const Cascade,
    delay: *mut T,
    input: *const T,
    input_stride: isize,
    output: *mut T,
    output_stride: isize,
    count: usize,
) {
    let Some(setup) = (unsafe { setup.as_ref() }) else {
        return;
    };
    let stages = setup.sections.len() + 1;
    unsafe {
        // For each boundary between sections: the value before last, then the last one.
        let mut past: Vec<[f64; 2]> = (0..stages)
            .map(|section| {
                [
                    at(delay, 1, 2 * section).double(),
                    at(delay, 1, 2 * section + 1).double(),
                ]
            })
            .collect();
        for step in 0..count {
            let mut value = at(input, input_stride, step).double();
            for (section, &[b0, b1, b2, a1, a2]) in setup.sections.iter().enumerate() {
                let [x2, x1] = past[section];
                let [y2, y1] = past[section + 1];
                let result = b0 * value + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
                past[section] = [x1, value];
                value = result;
            }
            let last = &mut past[stages - 1];
            *last = [last[1], value];
            put(output, output_stride, step, T::from_double(value));
        }
        for (section, [older, newer]) in past.into_iter().enumerate() {
            put(delay, 1, 2 * section, T::from_double(older));
            put(delay, 1, 2 * section + 1, T::from_double(newer));
        }
    }
}

extern "C" fn bank_create(coefficients: *const f64, sections: usize, channels: usize) -> *mut Bank {
    let Some(total) = sections.checked_mul(channels) else {
        return std::ptr::null_mut();
    };
    if coefficients.is_null() || total == 0 {
        return std::ptr::null_mut();
    }
    let sections = (0..total)
        .map(|place| {
            let coefficients = unsafe { read_coefficients(coefficients, place) };
            Section {
                coefficients,
                target: coefficients,
                active: true,
                ..Section::default()
            }
        })
        .collect();
    Box::into_raw(Box::new(Bank { channels, sections }))
}

extern "C" fn bank_destroy(setup: *mut Bank) {
    if !setup.is_null() {
        unsafe { drop(Box::from_raw(setup)) };
    }
}

extern "C" fn bank_copy_state(target: *mut Bank, source: *const Bank) {
    let (Some(target), Some(source)) = (unsafe { target.as_mut() }, unsafe { source.as_ref() }) else {
        return;
    };
    for (target, source) in target.sections.iter_mut().zip(&source.sections) {
        target.history = source.history;
    }
}

extern "C" fn bank_reset_state(setup: *mut Bank) {
    let Some(setup) = (unsafe { setup.as_mut() }) else {
        return;
    };
    for section in &mut setup.sections {
        section.history = [0.0; 4];
    }
}

/// Runs `work` on the sections of a block of the bank, with each one's place in the caller's array.
unsafe fn each_in_block(
    setup: *mut Bank,
    start_section: usize,
    start_channel: usize,
    section_count: usize,
    channel_count: usize,
    work: impl Fn(&mut Section, usize),
) {
    let Some(setup) = setup.as_mut() else { return };
    for section in 0..section_count {
        for step in 0..channel_count {
            let channel = start_channel + step;
            let place = (start_section + section) * setup.channels + channel;
            if channel < setup.channels && place < setup.sections.len() {
                work(&mut setup.sections[place], section * channel_count + step);
            }
        }
    }
}

extern "C" fn bank_set_coefficients<T: Real>(
    setup: *mut Bank,
    coefficients: *const T,
    start_section: usize,
    start_channel: usize,
    section_count: usize,
    channel_count: usize,
) {
    unsafe {
        each_in_block(
            setup,
            start_section,
            start_channel,
            section_count,
            channel_count,
            |section, place| {
                section.coefficients = read_coefficients(coefficients, place);
                section.target = section.coefficients;
                section.rate = 0.0;
            },
        );
    }
}

/// Like the above, but the coefficients glide to the new values sample by sample.
extern "C" fn bank_set_targets<T: Real>(
    setup: *mut Bank,
    targets: *const T,
    rate: f32,
    threshold: f32,
    start_section: usize,
    start_channel: usize,
    section_count: usize,
    channel_count: usize,
) {
    unsafe {
        each_in_block(
            setup,
            start_section,
            start_channel,
            section_count,
            channel_count,
            |section, place| {
                section.target = read_coefficients(targets, place);
                section.rate = f64::from(rate);
                section.threshold = f64::from(threshold);
                if rate == 0.0 {
                    section.coefficients = section.target;
                }
            },
        );
    }
}

/// One flag per section and channel; an inactive section passes its input through.
extern "C" fn bank_set_active(setup: *mut Bank, flags: *const bool) {
    let Some(setup) = (unsafe { setup.as_mut() }) else {
        return;
    };
    for (place, section) in setup.sections.iter_mut().enumerate() {
        section.active = unsafe { at(flags.cast::<u8>(), 1, place) } != 0;
    }
}

extern "C" fn bank_run<T: Real>(
    setup: *mut Bank,
    inputs: *const *const T,
    input_stride: isize,
    outputs: *const *mut T,
    output_stride: isize,
    count: usize,
) {
    let Some(setup) = (unsafe { setup.as_mut() }) else {
        return;
    };
    let channels = setup.channels;
    for channel in 0..channels {
        unsafe {
            let (input, output) = (at(inputs, 1, channel), at(outputs, 1, channel));
            for step in 0..count {
                let mut value = at(input, input_stride, step).double();
                for section in setup.sections.iter_mut().skip(channel).step_by(channels) {
                    value = section.step(value);
                }
                put(output, output_stride, step, T::from_double(value));
            }
        }
    }
}

/// Registers the biquad functions.
pub(super) fn register(registry: &mut Registry) {
    for ending in ["", "D"] {
        registry.function(&format!("vDSP_biquad_CreateSetup{ending}"), cascade_create as usize);
        registry.function(&format!("vDSP_biquad_DestroySetup{ending}"), cascade_destroy as usize);
        registry.function(&format!("vDSP_biquadm_CreateSetup{ending}"), bank_create as usize);
        registry.function(&format!("vDSP_biquadm_DestroySetup{ending}"), bank_destroy as usize);
        registry.function(&format!("vDSP_biquadm_CopyState{ending}"), bank_copy_state as usize);
        registry.function(&format!("vDSP_biquadm_ResetState{ending}"), bank_reset_state as usize);
        registry.function(
            &format!("vDSP_biquadm_SetActiveFilters{ending}"),
            bank_set_active as usize,
        );
        registry.function(
            &format!("vDSP_biquadm_SetCoefficientsDouble{ending}"),
            bank_set_coefficients::<f64> as usize,
        );
        registry.function(
            &format!("vDSP_biquadm_SetCoefficientsSingle{ending}"),
            bank_set_coefficients::<f32> as usize,
        );
        registry.function(
            &format!("vDSP_biquadm_SetTargetsDouble{ending}"),
            bank_set_targets::<f64> as usize,
        );
        registry.function(
            &format!("vDSP_biquadm_SetTargetsSingle{ending}"),
            bank_set_targets::<f32> as usize,
        );
    }
    both!(registry, "vDSP_biquad" => cascade_run, "vDSP_biquadm" => bank_run);
    registry.function("vDSP_biquad_SetCoefficientsDouble", cascade_set::<f64> as usize);
    registry.function("vDSP_biquad_SetCoefficientsSingle", cascade_set::<f32> as usize);
}
