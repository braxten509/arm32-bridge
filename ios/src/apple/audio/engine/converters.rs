//! `AVAudioConverter`: turns buffers of one format into another, at another rate if need be.
//!
//! Used by `super::register` and `super::compressed_converter`. Uses `super::{buffers, formats,
//! rate_reader, trouble}`. Plain samples are handled here; packed formats are handled by
//! `compressed_converter`, which shares the rate changing below.
//!
//! Main parts, in order: `Converter` and its table, registration, making, whole buffers,
//! converting with a block that brings more sound, and the shared rate changing.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::buffers::{samples_of, Samples};
use super::formats::{format_of, is_sound, is_usable_rate};
use super::rate_reader::{Block, RateReader};
use super::trouble::{report, report_system};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ERROR_PARAMETER: i32 = -50;

/// `AVAudioConverterOutputStatus`.
const HAVE_DATA: isize = 0;
pub(super) const INPUT_RAN_DRY: isize = 1;
pub(super) const END_OF_STREAM: isize = 2;
pub(super) const FAILED: isize = 3;
/// `AVAudioConverterInputStatus`.
const INPUT_GIVEN: isize = 0;
const INPUT_ENDED: isize = 2;

/// What a conversion carries from one call to the next.
#[derive(Default)]
pub(super) struct Converter {
    reader: RateReader,
    /// Sound the game brought that was not needed yet, with the channels of the rate changer.
    waiting: Vec<f32>,
    pub(super) ended: bool,
    /// Output frames still owed after the last input.
    owed: f64,
}

static CONVERTERS: Mutex<Option<HashMap<Id, Converter>>> = Mutex::new(None);

fn converters() -> MutexGuard<'static, Option<HashMap<Id, Converter>>> {
    CONVERTERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let class = define_class("AVAudioConverter", "NSObject", 8);
    methods(
        class,
        &[
            ("initFromFormat:toFormat:", init as usize),
            ("inputFormat", input_format as usize),
            ("outputFormat", output_format as usize),
            ("reset", reset as usize),
            ("convertToBuffer:fromBuffer:error:", convert_whole as usize),
            ("convertToBuffer:error:withInputFromBlock:", convert_with_block as usize),
            ("downmix", downmix as usize),
            ("setDownmix:", set_downmix as usize),
            ("sampleRateConverterQuality", quality as usize),
            ("setSampleRateConverterQuality:", set_quality as usize),
        ],
    );
    type_ids::bind_counted_class(class);
}

pub(super) fn init_pcm(this: Id, from: Id, to: Id) -> Id {
    init(this, 0, from, to)
}

pub(super) fn reset_pcm(this: Id) {
    reset(this, 0);
}

pub(super) fn convert_pcm_with_block(this: Id, to: Id, error: *mut Id, block: usize) -> isize {
    convert_with_block(this, 0, to, error, block)
}

extern "C" fn init(this: Id, _: Sel, from: Id, to: Id) -> Id {
    let plain = |format: Id| format_of(format).is_some_and(|format| is_sound(&format) && is_usable_rate(format.rate));
    if !plain(from) || !plain(to) {
        crate::log!("AVAudioConverter: only plain samples are converted here");
        return 0;
    }
    property_set_object(this, "from", from);
    property_set_object(this, "to", to);
    converters()
        .get_or_insert_with(HashMap::new)
        .insert(this, Converter::default());
    if !counted::is_tracked(this) {
        counted::track(this, |gone| {
            converters().as_mut().and_then(|converters| converters.remove(&gone));
        });
    }
    this
}

extern "C" fn input_format(this: Id, _: Sel) -> Id {
    property_get(this, "from").unwrap_or(0) as Id
}

extern "C" fn output_format(this: Id, _: Sel) -> Id {
    property_get(this, "to").unwrap_or(0) as Id
}

extern "C" fn reset(this: Id, _: Sel) {
    if let Some(converters) = converters().as_mut() {
        converters.insert(this, Converter::default());
    }
}

extern "C" fn downmix(this: Id, _: Sel) -> bool {
    property_get(this, "downmix").unwrap_or(0) != 0
}

extern "C" fn set_downmix(this: Id, _: Sel, wanted: u8) {
    property_set(this, "downmix", (wanted != 0) as u64);
}

extern "C" fn quality(this: Id, _: Sel) -> isize {
    const MEDIUM: u64 = 0x40;
    property_get(this, "quality").unwrap_or(MEDIUM) as isize
}

extern "C" fn set_quality(this: Id, _: Sel, quality: isize) {
    property_set(this, "quality", quality as u64);
}

/// Interleaved samples with their channels changed from `from` to `to`.
pub(super) fn with_channels(samples: Vec<f32>, from: usize, to: usize, downmix: bool) -> Vec<f32> {
    if from == to {
        return samples;
    }
    let mut out = Vec::with_capacity(samples.len() / from * to);
    for frame in samples.chunks_exact(from) {
        match (to, downmix) {
            (1, true) => out.push(frame.iter().sum::<f32>() / from as f32),
            _ if from == 1 => out.extend(std::iter::repeat_n(frame[0], to)),
            _ => out.extend((0..to).map(|channel| frame.get(channel).copied().unwrap_or(0.0))),
        }
    }
    out
}

extern "C" fn convert_whole(this: Id, selector: Sel, to: Id, from: Id, error: *mut Id) -> bool {
    let (Some(output), Some(input)) = (samples_of(to), samples_of(from)) else {
        return report(error, ERROR_PARAMETER, "a sound buffer is missing");
    };
    let frames = input.length();
    if input.format.rate != output.format.rate || frames > output.capacity {
        return report_system(error, ERROR_PARAMETER, "a whole buffer converts only at its own rate");
    }
    let channels = input.format.channels as usize;
    let mut samples = vec![0.0; frames * channels];
    input.read(0, channels, &mut samples);
    let out_channels = output.format.channels as usize;
    let samples = with_channels(samples, channels, out_channels, downmix(this, selector));
    output.write(0, out_channels, &samples);
    output.set_length(frames);
    true
}

/// Asks the game's block for more sound. Gives its samples, or `None` with the reason.
fn ask(block: usize, frames: usize, channels: usize) -> Result<Vec<f32>, isize> {
    type Input = extern "C" fn(usize, u32, *mut isize) -> Id;
    let code: Input = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let mut status = INPUT_GIVEN;
    let buffer = code(block, frames as u32, &mut status);
    match samples_of(buffer) {
        Some(input) if status == INPUT_GIVEN && input.length() > 0 => {
            let mut samples = vec![0.0; input.length() * channels];
            input.read(0, channels, &mut samples);
            Ok(samples)
        }
        _ if status == INPUT_GIVEN => Err(INPUT_RAN_DRY),
        _ if status == INPUT_ENDED => Err(END_OF_STREAM),
        _ => Err(INPUT_RAN_DRY),
    }
}

/// The largest number up to `most` that `fits`, where all smaller ones fit too.
fn largest(most: usize, fits: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, most + 1);
    while high - low > 1 {
        let middle = (low + high) / 2;
        match fits(middle) {
            true => low = middle,
            false => high = middle,
        }
    }
    low
}

extern "C" fn convert_with_block(this: Id, selector: Sel, to: Id, error: *mut Id, block: usize) -> isize {
    let shapes = format_of(input_format(this, selector)).zip(format_of(output_format(this, selector)));
    let (Some((from, into)), Some(output)) = (shapes, samples_of(to)) else {
        report(error, ERROR_PARAMETER, "a sound buffer is missing");
        return FAILED;
    };
    if block == 0 || output.capacity == 0 {
        report(
            error,
            ERROR_PARAMETER,
            "nothing brings sound to convert, or nothing takes it",
        );
        return FAILED;
    }
    // Out of the table while it works: the game's block may use other converters.
    let taken = converters().as_mut().and_then(|converters| converters.remove(&this));
    let mut converter = taken.unwrap_or_default();
    let step = Cell::new(from.rate / into.rate);
    let channels = from.channels as usize;
    let middle = middle_channels(channels, into.channels as usize);
    let downmix = downmix(this, selector) && into.channels == 1;
    let status = convert_stream(&mut converter, &output, &step, middle, &mut |missing| {
        ask(block, missing, channels).map(|samples| with_channels(samples, channels, middle, downmix))
    });
    // The game's block may have let go of the converter meanwhile.
    if counted::is_tracked(this) {
        converters().get_or_insert_with(HashMap::new).insert(this, converter);
    }
    status
}

/// The channels the rate is changed in: it works on one or two.
pub(super) fn middle_channels(from: usize, into: usize) -> usize {
    from.min(into).clamp(1, 2)
}

/// Fills `output` from sound that `bring` supplies, changing the rate by `step`.
///
/// `bring` is asked for about that many input frames and answers them with `middle` channels, or
/// the reason it has none. `step` is input frames for each output frame, and `bring` may correct
/// it once a decoder knows its real rate.
pub(super) fn convert_stream(
    converter: &mut Converter,
    output: &Samples,
    step: &Cell<f64>,
    middle: usize,
    bring: &mut dyn FnMut(usize) -> Result<Vec<f32>, isize>,
) -> isize {
    let wanted = output.capacity;
    let mut reason = HAVE_DATA;
    // Changing the rate looks a little ahead, so somewhat more has to come than goes out.
    let missing = |converter: &Converter| {
        let needed = converter.reader.needed(wanted, step.get());
        needed.saturating_sub(converter.waiting.len() / middle)
    };
    while !converter.ended && missing(converter) > 0 && reason == HAVE_DATA {
        match bring(missing(converter)) {
            Ok(samples) => {
                converter.owed += (samples.len() / middle) as f64 / step.get();
                converter.waiting.extend(samples);
            }
            Err(why) => {
                reason = why;
                converter.ended = why == END_OF_STREAM;
            }
        }
    }
    if reason == FAILED {
        output.set_length(0);
        return FAILED;
    }
    let step = step.get();
    let mut frames = (converter.owed.round().max(0.0) as usize).min(wanted);
    if !converter.ended {
        // What needs sound that is still to come waits for the next turn.
        let there = converter.waiting.len() / middle;
        let reader = &converter.reader;
        frames = largest(frames, |frames| reader.needed(frames, step) <= there);
    }
    let waiting = &mut converter.waiting;
    let made = converter.reader.read(frames, step, middle, &mut |count| {
        let given = (count * middle).min(waiting.len());
        let mut samples: Vec<f32> = waiting.drain(..given).collect();
        samples.resize(count * middle, 0.0);
        Some(Block {
            channels: middle,
            samples,
        })
    });
    converter.owed -= frames as f64;
    if let Some(block) = made {
        output.write(0, middle, &block.samples);
    }
    output.set_length(frames);
    match (frames, converter.ended) {
        (0, true) => END_OF_STREAM,
        (frames, _) if frames == wanted => HAVE_DATA,
        (_, true) => HAVE_DATA,
        _ => INPUT_RAN_DRY,
    }
}
