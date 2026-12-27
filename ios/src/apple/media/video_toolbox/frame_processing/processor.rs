//! `VTFrameProcessor`: the session, and running one step of processing.
//!
//! Used by `super::register`. Uses `super::{configurations, effects, parameters}`,
//! `super::super::{motion, pictures}` and `crate::apple::graphics::metal`.
//!
//! Main parts, in order: errors, reading frames and motion, each effect, the session methods.

use std::sync::{Mutex, MutexGuard};

use super::super::motion::{self, Field};
use super::super::pictures::{self, Picture};
use super::configurations::{self, Configuration};
use super::effects;
use super::parameters::{parameters, Effect, Frame, Parameters, FLOWS, FRAMES};
use crate::apple::core_data::collections;
use crate::apple::media::core_video::CmTime;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;

const SESSION_NOT_STARTED: isize = -19732;
const SESSION_ALREADY_ACTIVE: isize = -19733;
const UNSUPPORTED_INPUT: isize = -19737;
const PROCESSING_ERROR: isize = -19740;
const INVALID_PARAMETER: isize = -19741;

#[derive(Default)]
struct Processor {
    /// The configuration of the running session, held; zero when there is none.
    configuration: Mutex<Id>,
}

impl Processor {
    fn configuration(&self) -> MutexGuard<'_, Id> {
        self.configuration
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Drop for Processor {
    fn drop(&mut self) {
        counted::release(*self.configuration());
    }
}

static PROCESSORS: Kind<Processor> = Kind::new("VTFrameProcessor");

/// An autoreleased error of the frame processor's domain.
fn failure(code: isize) -> Id {
    let text = match code {
        SESSION_NOT_STARTED => "The processing session has not been started.",
        SESSION_ALREADY_ACTIVE => "A processing session is already running.",
        UNSUPPORTED_INPUT => "The frames cannot be processed.",
        INVALID_PARAMETER => "A parameter is not valid for this session.",
        _ => "Processing the frames failed.",
    };
    counted::autorelease(extras::error("VTFrameProcessorErrorDomain", code, text))
}

fn frame(object: Id) -> Option<&'static Frame> {
    FRAMES.value(object)
}

fn read(object: Id) -> Result<Picture, isize> {
    frame(object)
        .and_then(|frame| pictures::read(frame.buffer))
        .ok_or(UNSUPPORTED_INPUT)
}

fn write(picture: &Picture, object: Id) -> Result<(), isize> {
    let target = frame(object).ok_or(INVALID_PARAMETER)?;
    pictures::write(picture, target.buffer)
        .then_some(())
        .ok_or(PROCESSING_ERROR)
}

/// How `now` moved since `before`: from the caller's flow when there is one, else worked out here.
fn movement(before: &Picture, now: &Picture, flow: Id, block: usize) -> Result<Field, isize> {
    if (before.width, before.height) != (now.width, now.height) {
        return Err(UNSUPPORTED_INPUT);
    }
    let given = FLOWS
        .value(flow)
        .and_then(|flow| motion::read_vectors(flow.backward, now.width));
    Ok(given.unwrap_or_else(|| motion::estimate(before, now, block)))
}

fn numbers(array: Id) -> Vec<f32> {
    if !collections::is_array(array) {
        return Vec::new();
    }
    let items = collections::array_items(array);
    items
        .iter()
        .map(|&item| collections::number_as_f64(item) as f32)
        .collect()
}

fn objects(array: Id) -> Vec<Id> {
    if collections::is_array(array) {
        collections::array_items(array)
    } else {
        Vec::new()
    }
}

/// Writes one in-between frame for each phase into the matching destination.
fn write_between(before: &Picture, after: &Picture, field: &Field, step: &Parameters) -> Result<Vec<Id>, isize> {
    let (phases, destinations) = (numbers(step.phases), objects(step.destinations));
    if phases.is_empty() || phases.len() != destinations.len() {
        return Err(INVALID_PARAMETER);
    }
    for (&phase, &destination) in phases.iter().zip(&destinations) {
        write(&effects::between(before, after, field, phase), destination)?;
    }
    Ok(destinations)
}

/// Writes where every pixel goes, forwards and backwards, into the destination flow.
fn write_flow(step: &Parameters, block: usize) -> Result<(), isize> {
    let (source, next) = (read(step.source)?, read(step.next)?);
    let flow = FLOWS.value(step.destination_flow).ok_or(INVALID_PARAMETER)?;
    let forward = movement(&next, &source, 0, block)?;
    let backward = movement(&source, &next, 0, block)?;
    for (buffer, field) in [(flow.forward, forward), (flow.backward, backward)] {
        let (width, height) = (source.width, source.height);
        let written = motion::fill_vectors(buffer, |x, y, across, down| {
            field.at(x * width / across.max(1), y * height / down.max(1))
        });
        if !written {
            return Err(PROCESSING_ERROR);
        }
    }
    Ok(())
}

fn blur(step: &Parameters, block: usize) -> Result<(), isize> {
    let source = read(step.source)?;
    let field = if step.next != 0 {
        // The caller's forward flow already says where each pixel goes.
        let given = FLOWS
            .value(step.flow)
            .and_then(|flow| motion::read_vectors(flow.forward, source.width));
        match given {
            Some(field) => field,
            None => movement(&read(step.next)?, &source, 0, block)?,
        }
    } else {
        movement(&read(step.previous)?, &source, 0, block)?
    };
    write(
        &effects::blurred(&source, &field, step.strength as f32),
        step.destination,
    )
}

fn denoise(step: &Parameters, block: usize) -> Result<(), isize> {
    let source = read(step.source)?;
    let mut neighbours = Vec::new();
    if !step.discontinuity {
        for other in objects(step.previous_frames)
            .into_iter()
            .chain(objects(step.next_frames))
        {
            let other = read(other)?;
            let field = movement(&other, &source, 0, block)?;
            neighbours.push((other, field));
        }
    }
    let result = effects::cleaned(&source, &neighbours, step.filter_strength);
    write(&result, step.destination)
}

fn enlarge(step: &Parameters) -> Result<(), isize> {
    let source = read(step.source)?;
    let target = read(step.destination)?;
    write(
        &effects::enlarged(&source, target.width, target.height),
        step.destination,
    )
}

/// Does what `step` asks and gives the frames written.
fn perform(step: &Parameters, configuration: &Configuration) -> Result<Vec<Id>, isize> {
    let block = configuration.block_size();
    match step.effect {
        Effect::Convert => {
            let (source, next) = (read(step.source)?, read(step.next)?);
            let field = movement(&source, &next, step.flow, block)?;
            write_between(&source, &next, &field, step)
        }
        Effect::Interpolate => {
            let (previous, source) = (read(step.previous)?, read(step.source)?);
            let field = movement(&previous, &source, 0, block)?;
            write_between(&previous, &source, &field, step)
        }
        Effect::OpticalFlow => write_flow(step, block).map(|()| Vec::new()),
        Effect::MotionBlur => blur(step, block).map(|()| vec![step.destination]),
        Effect::Denoise => denoise(step, block).map(|()| vec![step.destination]),
        Effect::SuperResolve | Effect::Enlarge => enlarge(step).map(|()| vec![step.destination]),
    }
}

/// Checks the session and the parameters against each other, then performs the step.
fn run(processor: Id, step: Id) -> Result<Vec<Id>, isize> {
    let processor = PROCESSORS.value(processor).ok_or(SESSION_NOT_STARTED)?;
    let configuration = *processor.configuration();
    let configuration = configurations::configuration(configuration).ok_or(SESSION_NOT_STARTED)?;
    let step = parameters(step).ok_or(INVALID_PARAMETER)?;
    if !configuration.accepts(step.effect) {
        return Err(INVALID_PARAMETER);
    }
    perform(step, configuration)
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    PROCESSORS.adopt(this, Processor::default())
}

extern "C" fn start(this: Id, _: Sel, configuration: Id, error: *mut Id) -> u8 {
    let refuse = |code| {
        if !error.is_null() {
            unsafe { *error = failure(code) };
        }
        0
    };
    let Some(processor) = PROCESSORS.value(this) else {
        return refuse(SESSION_NOT_STARTED);
    };
    if configurations::configuration(configuration).is_none() {
        return refuse(INVALID_PARAMETER);
    }
    let mut running = processor.configuration();
    if *running != 0 {
        drop(running);
        return refuse(SESSION_ALREADY_ACTIVE);
    }
    *running = counted::retain(configuration);
    1
}

extern "C" fn end(this: Id, _: Sel) {
    if let Some(processor) = PROCESSORS.value(this) {
        let previous = std::mem::take(&mut *processor.configuration());
        counted::release(previous);
    }
}

/// Runs a block that takes one error object.
pub(super) unsafe fn answer(handler: usize, error: Id) {
    let header = handler as *const BlockHeader;
    let run: extern "C" fn(usize, Id) = std::mem::transmute((*header).invoke);
    run(handler, error);
}

extern "C" fn process_then(this: Id, _: Sel, step: Id, handler: usize) {
    let error = run(this, step).err().map_or(0, failure);
    if handler != 0 {
        unsafe { answer(handler, error) };
    }
}

/// Calls the handler once for every frame written, the last one marked as such.
extern "C" fn process_each(this: Id, _: Sel, step: Id, handler: usize) {
    let outcome = run(this, step);
    if handler == 0 {
        return;
    }
    let header = handler as *const BlockHeader;
    let report: extern "C" fn(usize, Id, CmTime, u8, Id) = unsafe { std::mem::transmute((*header).invoke) };
    match outcome {
        Ok(written) if written.is_empty() => report(handler, step, CmTime::INVALID, 1, 0),
        Ok(written) => {
            for (place, &object) in written.iter().enumerate() {
                let time = frame(object).map_or(CmTime::INVALID, |frame| frame.time);
                report(handler, step, time, u8::from(place + 1 == written.len()), 0);
            }
        }
        Err(code) => report(handler, step, CmTime::INVALID, 1, failure(code)),
    }
}

/// Does the step when the command buffer's earlier work is done.
extern "C" fn process_in_commands(this: Id, _: Sel, command_buffer: Id, step: Id) {
    let processor = counted::retain(this);
    let step = counted::retain(step);
    crate::apple::graphics::metal::run_after_commands(command_buffer, move || {
        if let Err(code) = run(processor, step) {
            crate::log!("VTFrameProcessor: processing failed ({code})");
        }
        counted::release(step);
        counted::release(processor);
    });
}

/// Makes the processor class.
pub(super) fn register() {
    PROCESSORS.define();
    methods(
        PROCESSORS.class(),
        &[
            ("init", init as usize),
            ("startSessionWithConfiguration:error:", start as usize),
            ("processWithParameters:completionHandler:", process_then as usize),
            ("processWithParameters:frameOutputHandler:", process_each as usize),
            ("processWithCommandBuffer:parameters:", process_in_commands as usize),
            ("endSession", end as usize),
        ],
    );
}
